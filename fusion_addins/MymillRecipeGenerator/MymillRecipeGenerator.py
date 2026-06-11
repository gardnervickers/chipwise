from __future__ import annotations

import tempfile
import traceback
import json
from pathlib import Path

import adsk.core

try:
    from .recipe_runner import (
        DEFAULT_MATERIALS,
        DEFAULT_STRATEGIES,
        MACHINE_OPTIONS,
        MATERIAL_OPTIONS,
        STRATEGY_OPTIONS,
        parse_csv,
        repo_root_from_addin,
        run_recipe_generator,
        summarize_payload,
        operation_parameter_updates,
        valid_presets,
        write_preview,
    )
except ImportError:
    from recipe_runner import (
        DEFAULT_MATERIALS,
        DEFAULT_STRATEGIES,
        MACHINE_OPTIONS,
        MATERIAL_OPTIONS,
        STRATEGY_OPTIONS,
        parse_csv,
        repo_root_from_addin,
        run_recipe_generator,
        summarize_payload,
        operation_parameter_updates,
        valid_presets,
        write_preview,
    )


ADDIN_NAME = "Mymill Recipe Generator"
COMMAND_ID = "mymillRecipeGeneratorCommand"
COMMAND_NAME = "Generate mymill Recipes"
COMMAND_DESCRIPTION = "Generate feeds and speeds for the selected CAM operation or tool."
WORKSPACE_ID = "CAMEnvironment"
PANEL_CANDIDATES = ("CAMActionPanel", "CAMScriptsAddinsPanel", "CAMManagePanel")

_handlers: list[adsk.core.EventHandler] = []
_controls: list[adsk.core.ToolbarControl] = []
_command_definition: adsk.core.CommandDefinition | None = None


def run(_context: str) -> None:
    app = adsk.core.Application.get()
    ui = app.userInterface
    command_definitions = ui.commandDefinitions
    command_definition = command_definitions.itemById(COMMAND_ID)
    if command_definition is None:
        command_definition = command_definitions.addButtonDefinition(
            COMMAND_ID,
            COMMAND_NAME,
            COMMAND_DESCRIPTION,
        )

    created_handler = _CommandCreatedHandler()
    command_definition.commandCreated.add(created_handler)
    _handlers.append(created_handler)

    for panel in _find_panels(ui):
        if panel.controls.itemById(COMMAND_ID) is None:
            control = panel.controls.addCommand(command_definition)
            control.isPromoted = True
            _controls.append(control)

    global _command_definition
    _command_definition = command_definition


def stop(_context: str) -> None:
    app = adsk.core.Application.get()
    ui = app.userInterface
    for control in list(_controls):
        try:
            control.deleteMe()
        except RuntimeError:
            pass
    _controls.clear()

    command_definition = ui.commandDefinitions.itemById(COMMAND_ID)
    if command_definition is not None:
        command_definition.deleteMe()

    _handlers.clear()


class _CommandCreatedHandler(adsk.core.CommandCreatedEventHandler):
    def notify(self, args: adsk.core.CommandCreatedEventArgs) -> None:
        try:
            command = args.command
            execute_handler = _CommandExecuteHandler()
            command.execute.add(execute_handler)
            _handlers.append(execute_handler)

            inputs = command.commandInputs
            inputs.addTextBoxCommandInput(
                "selection_help",
                "Selection",
                (
                    "Select one CAM operation or tool in the browser before running. "
                    "Preview is always written first. Tool libraries are never modified."
                ),
                3,
                True,
            )
            _add_dropdown(inputs, "machine", "Machine", MACHINE_OPTIONS, "mymill")
            _add_dropdown(inputs, "material", "Material", MATERIAL_OPTIONS, DEFAULT_MATERIALS[0])
            _add_dropdown(inputs, "strategy", "Strategy", STRATEGY_OPTIONS, DEFAULT_STRATEGIES[0])
            inputs.addStringValueInput("restarts", "Optimizer restarts", "48")
            inputs.addBoolValueInput(
                "apply_to_operation",
                "Apply to selected operation after confirmation",
                True,
                "",
                False,
            )
        except Exception:
            _show_exception()


class _CommandExecuteHandler(adsk.core.CommandEventHandler):
    def notify(self, args: adsk.core.CommandEventArgs) -> None:
        try:
            app = adsk.core.Application.get()
            ui = app.userInterface
            inputs = args.command.commandInputs
            machine = _input_value(inputs, "machine") or "mymill"
            materials = parse_csv(_input_value(inputs, "material"), DEFAULT_MATERIALS)
            strategies = parse_csv(_input_value(inputs, "strategy"), DEFAULT_STRATEGIES)
            restarts = int(_input_value(inputs, "restarts") or 48)
            apply_to_operation = bool(_input_value(inputs, "apply_to_operation"))
            selection = _selected_tool_json(ui)
            if selection is None:
                ui.messageBox("Select one CAM operation or tool first. No changes were made.")
                return

            run_result = run_recipe_generator(
                selection["tool_json"],
                repo_root=repo_root_from_addin(__file__),
                machine=machine,
                materials=materials,
                strategies=strategies,
                restarts=restarts,
            )
            output_path = Path(tempfile.gettempdir()) / "mymill-fusion-recipes-preview.json"
            write_preview(run_result.payload, output_path)
            summary = summarize_payload(run_result.payload)
            if run_result.returncode != 0 and run_result.payload.get("ok"):
                summary += f"\n\nGenerator exited with code {run_result.returncode}."
            if run_result.stderr.strip():
                summary += f"\n\nstderr:\n{run_result.stderr.strip()[:1200]}"
            summary += f"\n\nFull preview written to:\n{output_path}"
            summary += "\n\nNo tool-library presets were modified."
            if apply_to_operation:
                summary += "\n\n" + _maybe_apply_to_operation(ui, selection["operation"], run_result.payload)
            else:
                summary += "\n\nNo operation parameters were changed."
            ui.messageBox(summary)
        except Exception:
            _show_exception()


def _find_panels(ui: adsk.core.UserInterface):
    workspace = ui.workspaces.itemById(WORKSPACE_ID)
    if workspace is None:
        workspace = ui.activeWorkspace
    if workspace is None:
        return []
    panels = []
    for panel_id in PANEL_CANDIDATES:
        panel = workspace.toolbarPanels.itemById(panel_id)
        if panel is not None:
            panels.append(panel)
    if panels:
        return panels
    if workspace.toolbarPanels.count > 0:
        return [workspace.toolbarPanels.item(0)]
    return []


def _input_value(inputs: adsk.core.CommandInputs, input_id: str):
    item = inputs.itemById(input_id)
    if item is None:
        return None
    if hasattr(item, "selectedItem") and item.selectedItem is not None:
        return item.selectedItem.name
    if hasattr(item, "value"):
        return item.value
    if hasattr(item, "text"):
        return item.text
    return None


def _add_dropdown(
    inputs: adsk.core.CommandInputs,
    input_id: str,
    label: str,
    options: list[str],
    default: str,
):
    dropdown = inputs.addDropDownCommandInput(
        input_id,
        label,
        adsk.core.DropDownStyles.TextListDropDownStyle,
    )
    for option in options:
        dropdown.listItems.add(option, option == default)
    return dropdown


def _selected_tool_json(ui: adsk.core.UserInterface):
    selections = ui.activeSelections
    for index in range(selections.count):
        selection = selections.item(index)
        entity = selection.entity
        operation = _operation_from_entity(entity)
        if operation is not None:
            return {
                "operation": operation,
                "tool_json": _tool_json_from_operation(operation),
            }
        tool_json = _tool_json_from_tool(entity)
        if tool_json is not None:
            return {
                "operation": None,
                "tool_json": tool_json,
            }
    return None


def _operation_from_entity(entity):
    if entity is None:
        return None
    if hasattr(entity, "parameters") and hasattr(entity, "tool"):
        return entity
    for attr_name in ("operation", "parentOperation"):
        candidate = getattr(entity, attr_name, None)
        if candidate is not None and hasattr(candidate, "parameters"):
            return candidate
    return None


def _tool_json_from_operation(operation) -> str:
    tool = getattr(operation, "tool", None)
    if tool is not None:
        tool_json = _tool_json_from_tool(tool)
        if tool_json is not None:
            return tool_json
    return json.dumps({"data": [_tool_record_from_operation_parameters(operation)]})


def _tool_json_from_tool(tool) -> str | None:
    for method_name in ("toJson", "toJSON"):
        method = getattr(tool, method_name, None)
        if method is None:
            continue
        try:
            raw = method()
            json.loads(raw)
            return raw
        except Exception:
            pass
    record = _tool_record_from_object(tool)
    if record is None:
        return None
    return json.dumps({"data": [record]})


def _tool_record_from_object(tool) -> dict | None:
    diameter = _first_object_number(tool, ("diameter", "diameter_mm", "tool_diameter"))
    if diameter is None:
        return None
    return {
        "description": _first_object_text(tool, ("description", "name", "comment")) or "Selected Fusion tool",
        "type": _first_object_text(tool, ("type", "tool_type")) or "flat end mill",
        "unit": "millimeters",
        "geometry": {
            "DC": diameter,
            "LCF": _first_object_number(tool, ("fluteLength", "flute_length", "flute_length_mm")),
            "NOF": _first_object_number(tool, ("numberOfFlutes", "flutes", "flute_count")) or 2,
            "LB": _first_object_number(tool, ("bodyLength", "stickout", "stickout_mm")),
        },
        "GRADE": _first_object_text(tool, ("material", "grade")) or "carbide",
    }


def _tool_record_from_operation_parameters(operation) -> dict:
    parameters = operation.parameters
    return {
        "description": getattr(operation, "name", "Selected Fusion operation"),
        "type": _parameter_text(parameters, ("operation:tool_type", "tool_type")) or "flat end mill",
        "unit": "millimeters",
        "geometry": {
            "DC": _parameter_number(parameters, ("tool_diameter", "operation:tool_diameter", "tool:diameter")),
            "LCF": _parameter_number(parameters, ("tool_fluteLength", "operation:tool_fluteLength")),
            "NOF": _parameter_number(parameters, ("tool_numberOfFlutes", "operation:tool_numberOfFlutes")) or 2,
            "LB": _parameter_number(parameters, ("tool_bodyLength", "operation:tool_bodyLength", "tool_lengthBelowHolder")),
        },
        "GRADE": _parameter_text(parameters, ("tool_material", "operation:tool_material")) or "carbide",
    }


def _maybe_apply_to_operation(ui: adsk.core.UserInterface, operation, payload: dict) -> str:
    if operation is None:
        return "Generated from a tool selection, not an operation. No operation parameters were changed."
    presets = valid_presets(payload)
    if len(presets) != 1:
        return (
            f"Apply was requested, but {len(presets)} valid presets were generated. "
            "Use exactly one material and one strategy before applying. No operation parameters were changed."
        )
    preset = presets[0]["preset"]
    updates = operation_parameter_updates(preset, _parameter_names(operation.parameters))
    if not updates:
        return "Fusion did not expose matching feed/speed parameters on the selected operation. No changes were made."

    lines = ["Apply these changes to the selected operation?"]
    for parameter_name, expression in updates.items():
        parameter = operation.parameters.itemByName(parameter_name)
        old_expression = getattr(parameter, "expression", "")
        lines.append(f"{parameter_name}: {old_expression} -> {expression}")
    lines.append("")
    lines.append("This will not modify the tool library or overwrite any tool presets.")
    if not _confirm(ui, "\n".join(lines)):
        return "Apply was cancelled. No operation parameters were changed."

    applied = []
    for parameter_name, expression in updates.items():
        parameter = operation.parameters.itemByName(parameter_name)
        if parameter is None:
            continue
        parameter.expression = expression
        applied.append(parameter_name)
    return f"Applied {len(applied)} feed/speed parameter updates to the selected operation."


def _confirm(ui: adsk.core.UserInterface, message: str) -> bool:
    result = ui.messageBox(
        message,
        "Confirm mymill feeds/speeds apply",
        adsk.core.MessageBoxButtonTypes.OKCancelButtonType,
        adsk.core.MessageBoxIconTypes.QuestionIconType,
    )
    return result == adsk.core.DialogResults.DialogOK


def _parameter_names(parameters) -> set[str]:
    names = set()
    for index in range(parameters.count):
        parameter = parameters.item(index)
        name = getattr(parameter, "name", None)
        if name:
            names.add(name)
    return names


def _parameter_number(parameters, names: tuple[str, ...]) -> float | None:
    for name in names:
        parameter = parameters.itemByName(name)
        if parameter is None:
            continue
        value = getattr(parameter, "value", None)
        if isinstance(value, (int, float)):
            return float(value)
        parsed = _number_from_text(getattr(parameter, "expression", ""))
        if parsed is not None:
            return parsed
    return None


def _parameter_text(parameters, names: tuple[str, ...]) -> str | None:
    for name in names:
        parameter = parameters.itemByName(name)
        if parameter is None:
            continue
        value = getattr(parameter, "value", None)
        if isinstance(value, str) and value.strip():
            return value.strip()
        expression = getattr(parameter, "expression", "")
        if expression:
            return str(expression)
    return None


def _first_object_number(obj, names: tuple[str, ...]) -> float | None:
    for name in names:
        value = getattr(obj, name, None)
        if isinstance(value, (int, float)):
            return float(value)
        parsed = _number_from_text(value)
        if parsed is not None:
            return parsed
    return None


def _first_object_text(obj, names: tuple[str, ...]) -> str | None:
    for name in names:
        value = getattr(obj, name, None)
        if value is not None and str(value).strip():
            return str(value).strip()
    return None


def _number_from_text(value) -> float | None:
    if value is None:
        return None
    text = str(value).strip()
    token = ""
    for char in text:
        if char.isdigit() or char in ".-+":
            token += char
        elif token:
            break
    if not token:
        return None
    try:
        return float(token)
    except ValueError:
        return None


def _show_exception() -> None:
    app = adsk.core.Application.get()
    app.userInterface.messageBox(traceback.format_exc())

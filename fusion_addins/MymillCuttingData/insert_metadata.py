"""Versioned insert specifications; independent of cutting recommendations."""
import json
import math

GROUP = "MymillCuttingData"
KEY = "insert-v1"
TEXT_FIELDS = ("manufacturer", "part_number", "grade")
NUMBER_FIELDS = {"entering_angle_deg": 90, "nose_radius_mm": None, "cutting_edge_length_mm": None}


def validate(data):
    if not isinstance(data, dict) or data.get("version") != 1:
        raise ValueError("Unsupported insert metadata version")
    insert = data.get("insert")
    if not isinstance(insert, dict) or set(insert) - set(TEXT_FIELDS) - set(NUMBER_FIELDS):
        raise ValueError("Invalid insert specifications")
    clean = {}
    for key in TEXT_FIELDS:
        value = insert.get(key, "")
        if not isinstance(value, str) or len(value) > 200:
            raise ValueError("Invalid " + key)
        clean[key] = value.strip()
    for key, maximum in NUMBER_FIELDS.items():
        value = insert.get(key)
        if value is not None:
            if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0 or (maximum and value > maximum):
                raise ValueError("Invalid " + key)
        clean[key] = value
    return {"version": 1, "insert": clean}


def read(tool):
    attribute = tool.attributes.itemByName(GROUP, KEY)
    return validate(json.loads(attribute.value)) if attribute else None


def save(tool, library, data, expected):
    current = read(tool)
    if current != expected:
        raise ValueError("Insert information changed; reopen it before saving")
    clean = validate(data)
    attribute = tool.attributes.itemByName(GROUP, KEY)
    previous = attribute.value if attribute else None
    try:
        tool.attributes.add(GROUP, KEY, json.dumps(clean, sort_keys=True))
        if not library.updateTool(tool):
            raise ValueError("Fusion did not save the tool metadata")
        if read(tool) != clean:
            raise ValueError("Insert metadata readback failed")
    except Exception as error:
        if previous is None:
            added = tool.attributes.itemByName(GROUP, KEY)
            if added: added.deleteMe()
        else:
            tool.attributes.add(GROUP, KEY, previous)
        try:
            if not library.updateTool(tool):
                raise ValueError("Fusion rejected metadata restoration")
        except Exception as rollback_error:
            raise RuntimeError(f"{error}; metadata rollback incomplete: {rollback_error}") from error
        raise
    return clean


FACING_KEY = "facing-limits-v1"


def validate_facing(data):
    if not isinstance(data, dict):
        raise ValueError("Facing limits must be an object")
    chip = data.get("chipload_mm")
    if not isinstance(chip, dict):
        raise ValueError("Enter minimum and maximum chipload")
    values = [chip.get("minimum"), chip.get("maximum"), data.get("max_axial_doc_mm")]
    if any(isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v <= 0 for v in values):
        raise ValueError("Facing limits must be finite and greater than zero")
    if values[0] > values[1]:
        raise ValueError("Maximum chipload must be at least minimum")
    source = data.get("source")
    if not isinstance(source, str) or not source.strip() or len(source) > 500:
        raise ValueError("Describe the source of the facing limits")
    basis = data.get("basis")
    if basis not in ("manufacturer", "user_assumption"):
        raise ValueError("Invalid facing limit basis")
    return {"chipload_mm": {"minimum": values[0], "maximum": values[1]},
            "max_axial_doc_mm": values[2], "source": source.strip(), "basis": basis}


def read_facing(tool):
    attribute = tool.attributes.itemByName(GROUP, FACING_KEY)
    if not attribute:
        return {}
    data = json.loads(attribute.value)
    if not isinstance(data, dict) or data.get("version") != 1 or not isinstance(data.get("materials"), dict):
        raise ValueError("Unsupported saved facing limits")
    return {material: validate_facing(limits) for material, limits in data["materials"].items()}


def save_facing(tool, library, material, limits, expected):
    if not isinstance(material, str) or not material.strip() or len(material) > 200:
        raise ValueError("Choose a material before saving facing limits")
    materials = read_facing(tool)
    if materials.get(material) != expected:
        raise ValueError("Tool facing limits changed; reopen the operation before saving")
    clean = validate_facing(limits)
    materials[material] = clean
    attribute = tool.attributes.itemByName(GROUP, FACING_KEY)
    previous = attribute.value if attribute else None
    try:
        tool.attributes.add(GROUP, FACING_KEY, json.dumps({"version": 1, "materials": materials}, sort_keys=True))
        if not library.updateTool(tool):
            raise ValueError("Fusion did not save the tool facing limits")
        if read_facing(tool).get(material) != clean:
            raise ValueError("Facing limits readback failed")
    except Exception as error:
        if previous is None:
            added = tool.attributes.itemByName(GROUP, FACING_KEY)
            if added: added.deleteMe()
        else:
            tool.attributes.add(GROUP, FACING_KEY, previous)
        try:
            if not library.updateTool(tool):
                raise ValueError("Fusion rejected metadata restoration")
        except Exception as rollback_error:
            raise RuntimeError(f"{error}; facing limits rollback incomplete: {rollback_error}") from error
        raise
    return clean


from contextlib import contextmanager


@contextmanager
def preserve_cutting_parameters(operations):
    """ToolLibrary.updateTool can reset operation overrides even for metadata."""
    names = {"tool_spindleSpeed", "tool_surfaceSpeed", "maximumStepdown", "maximumStepover",
             "optimalLoad", "stepover", "threadPitch"}
    before = [(op, {p.name: p.expression for p in op.parameters
                    if p.name.startswith("tool_") or p.name in names}) for op in operations]
    try:
        yield
    finally:
        errors = []
        for op, expressions in before:
            for name, expression in expressions.items():
                try:
                    parameter = op.parameters.itemByName(name)
                    if parameter is None:
                        raise ValueError("Parameter disappeared")
                    if parameter.expression != expression:
                        parameter.expression = expression
                    if parameter.expression != expression:
                        raise ValueError("Expression readback mismatch")
                except Exception as error:
                    errors.append(f"{op.operationId}/{name}: {error}")
        if errors:
            raise RuntimeError("Tool metadata saved but cutting-setting restoration incomplete: " + "; ".join(errors))

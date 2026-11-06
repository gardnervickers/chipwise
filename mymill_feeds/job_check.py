"""Check a CAM job before posting: tool numbers against LinuxCNC tool.tbl and
known post hazards. Also builds the tool list for loading the rack.

Pure and standalone: the Fusion add-in loads this file by path, so it must
not use package-relative imports. tool.tbl is only read, never written.

Each operation is a dict built by the add-in:
  id, name, setup, strategy, cycle_type, tool_guid, tool_type, tool_number,
  tool_diameter_mm, tool_description, vendor, product_id, manual_tool_change,
  stickout_mm, has_toolpath, toolpath_valid, suppressed
"""
import re

TOOL_LINE = re.compile(r"^T(?P<tool>\d+)\s+P(?P<pocket>\d+)(?P<body>[^;]*)(?:;(?P<label>.*))?$")
TOOL_VALUE = re.compile(r"(?P<key>[A-Z])(?P<value>[-+]?\d+(?:\.\d+)?)")
PART_PROBE = 99
DIAMETER_TOLERANCE_MM = 0.01
TAPPING = re.compile(r"tapping")


def parse_tool_table(text):
    """{tool number: {pocket, diameter_mm, z_offset_mm, label}} from tool.tbl text (mm)."""
    table = {}
    for raw in text.splitlines():
        match = TOOL_LINE.match(raw.strip())
        if not match:
            continue
        values = {m.group("key"): float(m.group("value")) for m in TOOL_VALUE.finditer(match.group("body"))}
        table[int(match.group("tool"))] = {
            "pocket": int(match.group("pocket")),
            "diameter_mm": values.get("D"),
            "z_offset_mm": values.get("Z"),
            "label": (match.group("label") or "").strip(),
        }
    return table


def _issue(level, code, message, ops):
    return {"level": level, "code": code, "message": message, "operations": sorted({str(op["id"]) for op in ops})}


def _names(ops, limit=3):
    names = [op["name"] for op in ops]
    return ", ".join(names[:limit]) + (f" and {len(names) - limit} more" if len(names) > limit else "")


def _geometry(op):
    diameter = op.get("tool_diameter_mm")
    return (op.get("tool_type"), round(diameter, 3) if isinstance(diameter, (int, float)) else None)


def check_job(operations, tool_table, rigid_tapping=None):
    """Issues (block before posting, or warn) and the rack tool list.

    ``tool_table`` is the parsed tool.tbl, or None when it could not be read.
    ``rigid_tapping`` is a list of NC program names that post with rigid
    tapping on, [] when none do, or None when it is unknown.
    """
    ops = [op for op in operations if not op.get("suppressed")]
    issues = []
    if tool_table is None:
        issues.append(_issue("warn", "no_tool_table", "tool.tbl could not be read, so tool numbers were not checked against the machine.", []))

    by_number = {}
    for op in ops:
        if op.get("tool_guid") is None and op.get("tool_number") is None:
            continue
        number = op.get("tool_number")
        if not isinstance(number, int) or number <= 0:
            issues.append(_issue("block", "no_number", f"{op['name']} has no tool number.", [op]))
            continue
        by_number.setdefault(number, []).append(op)

    for number, users in sorted(by_number.items()):
        label = f"T{number}"
        geometries = {_geometry(op) for op in users}
        if len(geometries) > 1:
            issues.append(_issue("block", "number_reused", f"{label} is used for {len(geometries)} different tools ({_names(users)}).", users))
        manual = [op for op in users if op.get("manual_tool_change")]
        if manual:
            issues.append(_issue("block", "manual_tool_change", f"{label} has Fusion's manual tool change set; the LinuxCNC post then skips the M6 tool change. Clear it in the tool's Post processor tab.", manual))
        probing = any(op.get("strategy") in ("probe", "probe_geometry") or "probe" in str(op.get("tool_type", "")).lower() for op in users)
        if probing and number != PART_PROBE:
            issues.append(_issue("block", "probe_number", f"Probing uses {label}; the machine's part probe is T{PART_PROBE}.", users))
        if tool_table is None:
            continue
        entry = tool_table.get(number)
        if entry is None:
            issues.append(_issue("block", "not_in_tool_table", f"{label} is not in tool.tbl.", users))
            continue
        if probing:
            continue
        diameters = {op.get("tool_diameter_mm") for op in users if isinstance(op.get("tool_diameter_mm"), (int, float))}
        table_d = entry.get("diameter_mm")
        if not table_d:
            issues.append(_issue("warn", "no_table_diameter", f"{label} has no diameter in tool.tbl ({entry['label'] or 'no remark'}).", users))
        else:
            for diameter in diameters:
                if abs(diameter - table_d) > DIAMETER_TOLERANCE_MM:
                    issues.append(_issue("block", "diameter_mismatch", f"{label} is {diameter:g} mm in Fusion but {table_d:g} mm in tool.tbl ({entry['label'] or 'no remark'}).", users))
        if not entry.get("z_offset_mm"):
            issues.append(_issue("block", "zero_z_offset", f"{label} has no measured Z offset in tool.tbl. Measure its length before running.", users))

    # One physical tool (same vendor and product id) under two numbers.
    by_product = {}
    for op in ops:
        if op.get("vendor") and op.get("product_id") and isinstance(op.get("tool_number"), int):
            by_product.setdefault((op["vendor"], op["product_id"]), set()).add(op["tool_number"])
    for (vendor, product), numbers in sorted(by_product.items()):
        if len(numbers) > 1:
            users = [op for op in ops if (op.get("vendor"), op.get("product_id")) == (vendor, product)]
            issues.append(_issue("warn", "tool_two_numbers", f"{vendor} {product} is used as {', '.join('T%d' % n for n in sorted(numbers))}.", users))

    taps = [op for op in ops if op.get("strategy") == "drill" and TAPPING.search(str(op.get("cycle_type") or ""))]
    if taps and rigid_tapping is None:
        issues.append(_issue("warn", "rigid_tapping", "Tapping with the LinuxCNC post: check that Use rigid tapping is off unless the spindle is synchronized (the post turns it on by default).", taps))
    elif taps and rigid_tapping:
        issues.append(_issue("block", "rigid_tapping", f"{', '.join(rigid_tapping)} posts tapping as rigid tapping. Turn Use rigid tapping off for a floating tap holder.", taps))

    missing = [op for op in ops if not op.get("has_toolpath")]
    if missing:
        issues.append(_issue("block", "no_toolpath", f"{len(missing)} operation{'s have' if len(missing) > 1 else ' has'} no toolpath: {_names(missing)}.", missing))
    stale = [op for op in ops if op.get("has_toolpath") and not op.get("toolpath_valid")]
    if stale:
        issues.append(_issue("block", "stale_toolpath", f"{len(stale)} toolpath{'s are' if len(stale) > 1 else ' is'} out of date: {_names(stale)}. Regenerate before posting.", stale))

    tools = []
    for number, users in sorted(by_number.items()):
        first = users[0]
        entry = (tool_table or {}).get(number) or {}
        tools.append({"number": number, "description": first.get("tool_description") or entry.get("label") or "",
                      "diameter_mm": first.get("tool_diameter_mm"), "stickout_mm": first.get("stickout_mm"),
                      "z_offset_mm": entry.get("z_offset_mm"), "in_tool_table": bool(entry),
                      "operations": [op["name"] for op in users]})
    order = {"block": 0, "warn": 1}
    issues.sort(key=lambda issue: order[issue["level"]])
    return {"ok": not any(issue["level"] == "block" for issue in issues), "issues": issues, "tools": tools}

"""Chipwise tool values on the document tool and in Fusion tool libraries.

Duck-typed against the Fusion API so the logic is testable without Fusion:
``tool`` is an adsk.cam.Tool, ``libraries`` is adsk.cam.ToolLibraries and
``tool_factory`` is adsk.cam.Tool.createFromJson. The value contract
(validation, attribute group and key) comes from mymill_feeds/tool_values.py.
"""
import json


def read(tool, contract):
    attribute = tool.attributes.itemByName(contract.GROUP, contract.KEY)
    return contract.validate_attribute(json.loads(attribute.value))["values"] if attribute else {}


def _write_attribute(tool, contract, values):
    tool.attributes.add(contract.GROUP, contract.KEY, json.dumps({"version": 1, "values": values}, sort_keys=True))


def save_document(tool, library, contract, values, expected):
    """Merge values into the document tool's attribute, with readback and rollback."""
    current = read(tool, contract)
    if current != (expected or {}):
        raise ValueError("Tool values changed; reopen the operation before saving")
    entered = contract.validate_values(values)
    if not entered:
        raise ValueError("Enter a value to save")
    merged = {**current, **entered}
    attribute = tool.attributes.itemByName(contract.GROUP, contract.KEY)
    previous = attribute.value if attribute else None
    try:
        _write_attribute(tool, contract, merged)
        if not library.updateTool(tool):
            raise ValueError("Fusion did not save the tool values")
        if read(tool, contract) != merged:
            raise ValueError("Tool values readback failed")
    except Exception as error:
        if previous is None:
            added = tool.attributes.itemByName(contract.GROUP, contract.KEY)
            if added:
                added.deleteMe()
        else:
            tool.attributes.add(contract.GROUP, contract.KEY, previous)
        try:
            if not library.updateTool(tool):
                raise ValueError("Fusion rejected tool value restoration")
        except Exception as rollback_error:
            raise RuntimeError(f"{error}; tool value rollback incomplete: {rollback_error}") from error
        raise
    return merged


# Library locations a person can write to. Fusion's own sample libraries are read only.
WRITABLE_LOCATIONS = (("HubLibraryLocation", "Hub"), ("CloudLibraryLocation", "Cloud"),
                      ("LocalLibraryLocation", "Local"), ("NetworkLibraryLocation", "Network"))


def _name(url):
    leaf = getattr(url, "leafName", "") or url.toString().rstrip("/").rsplit("/", 1)[-1]
    for extension in (".json", ".hub"):
        if leaf.lower().endswith(extension):
            return leaf[:-len(extension)]
    return leaf


def list_libraries(libraries, locations, max_depth=4):
    """Every tool library under the writable locations: [{url, name, location, folder}]."""
    found, seen = [], set()
    for attr, label in WRITABLE_LOCATIONS:
        location = getattr(locations, attr, None)
        if location is None:
            continue
        try:
            root = libraries.urlByLocation(location)
        except Exception:
            continue
        if root is None:
            continue
        stack = [(root, [], 0)]
        while stack:
            folder, path, depth = stack.pop()
            try:
                assets = list(libraries.childAssetURLs(folder))
            except Exception:
                assets = []
            for url in assets:
                key = url.toString()
                # An open document's own tool library is not a library to save into.
                if key in seen or key.startswith("document:"):
                    continue
                seen.add(key)
                found.append({"url": key, "name": _name(url), "location": label, "folder": "/".join(path)})
            if depth < max_depth:
                try:
                    children = list(libraries.childFolderURLs(folder))
                except Exception:
                    children = []
                for child in reversed(children):
                    stack.append((child, path + [_name(child)], depth + 1))
    return found


def _number(record):
    post = record.get("post-process") or {}
    return post.get("number") if isinstance(post, dict) else None


def _same_geometry(a, b):
    ga, gb = a.get("geometry") or {}, b.get("geometry") or {}
    for key in ("DC", "NOF", "LCF"):
        x, y = ga.get(key), gb.get(key)
        if x is None or y is None:
            if x != y:
                return False
        elif abs(float(x) - float(y)) > 1e-6:
            return False
    return a.get("type") == b.get("type") and a.get("unit") == b.get("unit")


def find_tool(library, record):
    """(index, how) of the library tool matching a document tool record, or (None, None).

    Order: Fusion guid, then vendor plus product id, then tool number with the
    same type and diameter, flute count and flute length.
    """
    tools = []
    for index in range(library.count):
        try:
            tools.append((index, json.loads(library.item(index).toJson())))
        except Exception:
            continue
    guid = record.get("guid")
    if guid:
        for index, other in tools:
            if other.get("guid") == guid:
                return index, "guid"
    vendor, product = record.get("vendor"), record.get("product-id")
    if vendor and product:
        for index, other in tools:
            if other.get("vendor") == vendor and other.get("product-id") == product and _same_geometry(record, other):
                return index, "product"
    number = _number(record)
    if number is not None:
        for index, other in tools:
            if _number(other) == number and _same_geometry(record, other):
                return index, "number"
    return None, None


def source_library(libraries, entries, record, url_factory):
    """URL of the first listed library holding this tool's Fusion guid, if any."""
    guid = record.get("guid")
    if not guid:
        return None
    for entry in entries:
        try:
            library = libraries.toolLibraryAtURL(url_factory(entry["url"]))
        except Exception:
            continue
        if library is not None and find_tool(library, {"guid": guid})[1] == "guid":
            return entry["url"]
    return None


def upsert(libraries, url, document_tool, contract, values, tool_factory, url_factory):
    """Write values onto the matching library tool, or add the tool, then save the library."""
    url = url_factory(url)
    library = libraries.toolLibraryAtURL(url)
    if library is None:
        raise ValueError("Tool library not found")
    record = json.loads(document_tool.toJson())
    index, how = find_tool(library, record)
    if index is None:
        tool = tool_factory(document_tool.toJson())
        if tool is None:
            raise ValueError("Fusion could not copy the tool")
        merged = contract.validate_values(values)
        _write_attribute(tool, contract, merged)
        library.add(tool)
        action = "added"
    else:
        tool = library.item(index)
        merged = {**read(tool, contract), **contract.validate_values(values)}
        _write_attribute(tool, contract, merged)
        # Fusion drops attribute edits on a library tool unless the library is told it changed.
        if not library.updateTool(tool):
            raise ValueError("Fusion did not update the library tool")
        action = "updated"
    if not libraries.updateToolLibrary(url, library):
        raise ValueError("Fusion did not save the tool library")
    again = libraries.toolLibraryAtURL(url)
    found, _ = find_tool(again, record) if again is not None else (None, None)
    if found is None:
        raise ValueError("The saved library does not contain the tool")
    saved = read(again.item(found), contract)
    if any(saved.get(key) != value for key, value in merged.items()):
        raise ValueError("The library saved the tool without its Chipwise values")
    return {"action": action, "match": how, "values": saved}

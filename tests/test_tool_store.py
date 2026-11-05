import importlib.util
import json
from pathlib import Path

import pytest

from mymill_feeds import tool_values as contract

spec = importlib.util.spec_from_file_location("tool_store_under_test", Path(__file__).parents[1] / "fusion_addins/MymillCuttingData/tool_store.py")
store = importlib.util.module_from_spec(spec)
spec.loader.exec_module(store)


class Attribute:
    def __init__(self, owner, key, value):
        self.owner, self.key, self.value = owner, key, value

    def deleteMe(self):
        self.owner.pop(self.key)


class Attributes:
    def __init__(self):
        self.items = {}

    def itemByName(self, group, name):
        return self.items.get((group, name))

    def add(self, group, name, value):
        self.items[(group, name)] = Attribute(self.items, (group, name), value)
        return self.items[(group, name)]


class Tool:
    def __init__(self, record):
        self.record = record
        self.attributes = Attributes()

    def toJson(self):
        return json.dumps(self.record)


def _values(tool):
    return {key: attribute.value for key, attribute in tool.attributes.items.items()}


class Library:
    def __init__(self, tools=()):
        self.tools = list(tools)
        # Like Fusion, a library keeps a tool's attribute edits only after updateTool (or add).
        self.committed = {id(tool): _values(tool) for tool in self.tools}
        self.updates = 0
        self.accept = True

    @property
    def count(self):
        return len(self.tools)

    def item(self, index):
        return self.tools[index]

    def add(self, tool):
        self.tools.append(tool)
        self.committed[id(tool)] = _values(tool)

    def updateTool(self, tool):
        self.updates += 1
        self.committed[id(tool)] = _values(tool)
        return self.accept


class URL:
    def __init__(self, text):
        self.text = text
        self.leafName = text.rstrip("/").rsplit("/", 1)[-1]

    def toString(self):
        return self.text


class Libraries:
    """Saved libraries are deep copies, as a Fusion reload would be."""

    def __init__(self, tree, saved):
        self.tree, self.saved, self.keep_attributes = tree, saved, True

    def urlByLocation(self, location):
        return URL(location) if location in self.tree else None

    def childFolderURLs(self, url):
        return [URL(u) for u in self.tree.get(url.toString(), {}).get("folders", [])]

    def childAssetURLs(self, url):
        return [URL(u) for u in self.tree.get(url.toString(), {}).get("assets", [])]

    def toolLibraryAtURL(self, url):
        library = self.saved.get(url.toString())
        if library is None:
            return None
        copy = Library()
        for tool in library.tools:
            clone = Tool(json.loads(tool.toJson()))
            clone.attributes.items = {k: Attribute(clone.attributes.items, k, a.value) for k, a in tool.attributes.items.items()}
            copy.add(clone)
        return copy

    def updateToolLibrary(self, url, library):
        for tool in library.tools:
            committed = library.committed.get(id(tool), {})
            tool.attributes.items = {k: Attribute(tool.attributes.items, k, v) for k, v in committed.items()}
        if not self.keep_attributes:
            for tool in library.tools:
                tool.attributes.items.clear()
        self.saved[url.toString()] = library
        return True


def record(guid="g1", number=22, **extra):
    return {"guid": guid, "type": "flat end mill", "unit": "millimeters", "post-process": {"number": number},
            "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18}, **extra}


Locations = type("Locations", (), {"HubLibraryLocation": "hub:/", "LocalLibraryLocation": "local:/", "NetworkLibraryLocation": "network:/", "Fusion360LibraryLocation": "samples:/"})


def make_libraries(saved):
    tree = {"hub:/": {"folders": ["hub:/Shop"], "assets": []},
            "hub:/Shop": {"assets": ["hub:/Shop/mymill rack.json", "hub:/Shop/Borrowed.hub"]},
            "network:/": {"assets": ["document://09b7b5ab-c448"]},
            "local:/": {"assets": ["local:/Local tools.json"]},
            "samples:/": {"assets": ["samples:/Harvey.json"]}}
    return Libraries(tree, saved)


def test_save_document_merges_values_and_reads_back():
    tool, library = Tool(record()), Library()
    assert store.save_document(tool, library, contract, {"stickout_mm": 20}, None) == {"stickout_mm": 20}
    assert store.save_document(tool, library, contract, {"helix_angle_deg": 35}, {"stickout_mm": 20}) == {"stickout_mm": 20, "helix_angle_deg": 35}
    assert store.read(tool, contract) == {"stickout_mm": 20, "helix_angle_deg": 35} and library.updates == 2


def test_save_document_rejects_stale_expected_and_rolls_back_rejected_writes():
    tool, library = Tool(record()), Library()
    store.save_document(tool, library, contract, {"stickout_mm": 20}, None)
    with pytest.raises(ValueError, match="changed"):
        store.save_document(tool, library, contract, {"stickout_mm": 30}, None)
    library.accept = False
    with pytest.raises(Exception):
        store.save_document(tool, library, contract, {"stickout_mm": 30}, {"stickout_mm": 20})
    assert store.read(tool, contract) == {"stickout_mm": 20}


def test_lists_writable_libraries_only_with_folders():
    rows = store.list_libraries(make_libraries({}), Locations)
    assert rows == [{"url": "hub:/Shop/mymill rack.json", "name": "mymill rack", "location": "Hub", "folder": "Shop"},
                    {"url": "hub:/Shop/Borrowed.hub", "name": "Borrowed", "location": "Hub", "folder": "Shop"},
                    {"url": "local:/Local tools.json", "name": "Local tools", "location": "Local", "folder": ""}]


def test_find_tool_matches_guid_then_product_then_number_with_geometry():
    library = Library([Tool(record("a", 5)), Tool(record("b", 22, vendor="Harvey", **{"product-id": "123"})), Tool(record("c", 22))])
    assert store.find_tool(library, record("b")) == (1, "guid")
    assert store.find_tool(library, record("x", 9, vendor="Harvey", **{"product-id": "123"})) == (1, "product")
    assert store.find_tool(library, record("x", 5)) == (0, "number")
    other = record("x", 5)
    other["geometry"]["DC"] = 8
    assert store.find_tool(library, other) == (None, None)


def test_upsert_updates_a_matching_library_tool_and_keeps_its_other_values():
    existing = Tool(record())
    existing.attributes.add(contract.GROUP, contract.KEY, json.dumps({"version": 1, "values": {"flutes": 3}}))
    saved = {"hub:/Shop/mymill rack.json": Library([existing])}
    libraries = make_libraries(saved)
    out = store.upsert(libraries, "hub:/Shop/mymill rack.json", Tool(record()), contract, {"stickout_mm": 20}, None, URL)
    assert out == {"action": "updated", "match": "guid", "values": {"flutes": 3, "stickout_mm": 20}}


def test_upsert_adds_a_tool_the_library_does_not_have():
    saved = {"local:/Local tools.json": Library()}
    libraries = make_libraries(saved)
    out = store.upsert(libraries, "local:/Local tools.json", Tool(record()), contract, {"stickout_mm": 20},
                       lambda text: Tool(json.loads(text)), URL)
    assert out["action"] == "added" and saved["local:/Local tools.json"].count == 1


def test_upsert_reports_a_library_that_drops_attributes():
    saved = {"local:/Local tools.json": Library([Tool(record())])}
    libraries = make_libraries(saved)
    libraries.keep_attributes = False
    with pytest.raises(ValueError, match="without its Chipwise values"):
        store.upsert(libraries, "local:/Local tools.json", Tool(record()), contract, {"stickout_mm": 20}, None, URL)


def test_source_library_is_the_one_holding_the_guid():
    saved = {"local:/Local tools.json": Library([Tool(record("other"))]), "hub:/Shop/mymill rack.json": Library([Tool(record("g1"))])}
    libraries = make_libraries(saved)
    rows = store.list_libraries(libraries, Locations)
    assert store.source_library(libraries, rows, record("g1"), URL) == "hub:/Shop/mymill rack.json"
    assert store.source_library(libraries, rows, record("missing"), URL) is None

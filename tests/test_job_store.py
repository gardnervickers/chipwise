import importlib.util
import json
from pathlib import Path

import pytest

spec = importlib.util.spec_from_file_location("job_store_under_test", Path(__file__).parents[1] / "fusion_addins/MymillCuttingData/job_store.py")
store = importlib.util.module_from_spec(spec)
spec.loader.exec_module(store)


class Attribute:
    def __init__(self, items, key, value):
        self.items, self.key, self.value = items, key, value

    def deleteMe(self):
        self.items.pop(self.key)


class Entity:
    def __init__(self):
        self.items = {}
        self.attributes = self

    def itemByName(self, group, name):
        return self.items.get((group, name))

    def add(self, group, name, value):
        self.items[(group, name)] = Attribute(self.items, (group, name), value)


def test_round_trip_and_removal():
    op = Entity()
    assert store.write(op, "operation", {"max_doc_mm": 4.5, "calculation_mode": "roughing", "radial_chip_thinning": None, "bound_modes": {"max_doc_mm": "length"}}) == \
        {"max_doc_mm": 4.5, "calculation_mode": "roughing", "radial_chip_thinning": None, "bound_modes": {"max_doc_mm": "length"}}
    assert json.loads(op.items[("MymillCuttingData", "operation-v1")].value)["max_doc_mm"] == 4.5
    assert store.write(op, "operation", {}) is None and not op.items


def test_setup_and_operation_use_separate_attributes():
    entity = Entity()
    store.write(entity, "setup", {"material": "aluminum"})
    assert store.read(entity, "operation") is None and store.read(entity, "setup") == {"material": "aluminum"}


@pytest.mark.parametrize("value", [[1], {"x": float("nan")}, {"x": [1]}, {"": 1}, {f"k{i}": "y" * 200 for i in range(30)}])
def test_rejects_bad_settings(value):
    with pytest.raises(ValueError):
        store.write(Entity(), "operation", value)


def test_unreadable_attribute_reads_as_nothing():
    entity = Entity()
    entity.add("MymillCuttingData", "operation-v1", "not json")
    assert store.read(entity, "operation") is None

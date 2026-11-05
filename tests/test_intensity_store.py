import importlib.util
from pathlib import Path

import pytest

spec = importlib.util.spec_from_file_location("intensity_store", Path(__file__).parents[1] / "fusion_addins/MymillCuttingData/intensity_store.py")
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class Attribute:
    def __init__(self, owner, key, value):
        self.owner, self.key, self.value = owner, key, value

    def deleteMe(self):
        del self.owner.items[self.key]


class Attributes:
    def __init__(self):
        self.items = {}

    def itemByName(self, group, key):
        return self.items.get((group, key))

    def add(self, group, key, value):
        self.items[(group, key)] = Attribute(self, (group, key), value)
        return self.items[(group, key)]


class Operation:
    def __init__(self):
        self.attributes = Attributes()


def test_an_operation_without_an_intensity_follows_its_setup():
    assert m.read(Operation()) is None


def test_save_read_and_clear():
    op = Operation()
    assert m.write(op, 72.4) == 72
    assert m.read(op) == 72
    assert m.write(op, 0) == 0
    assert m.write(op, None) is None
    assert m.read(op) is None and not op.attributes.items


@pytest.mark.parametrize("value", [-1, 101, float("nan"), True, "50"])
def test_invalid_values_are_refused(value):
    with pytest.raises(ValueError):
        m.write(Operation(), value)


def test_a_damaged_attribute_reads_as_unset():
    op = Operation()
    op.attributes.add(m.GROUP, m.KEY, "heavy")
    assert m.read(op) is None

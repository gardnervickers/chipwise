"""Compare the authored intent profiles to data embedded in the Rust crate."""

import json
from pathlib import Path

import pytest
import yaml


PROFILES = Path(__file__).resolve().parent
TABLES = PROFILES.parents[2] / "crates/chipwise-feeds/src/tables"


@pytest.mark.parametrize("table", ["intent_presets", "coolant_effects"])
def test_embedded_table_matches_profile(table):
    profile = yaml.safe_load((PROFILES / f"{table}.yml").read_text(encoding="utf-8"))
    embedded = json.loads((TABLES / f"{table}.json").read_text(encoding="utf-8"))
    assert profile == embedded

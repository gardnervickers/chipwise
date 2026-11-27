"""Compare the authored intent profiles to data embedded in the Rust crate."""

import json
from pathlib import Path

import pytest
import yaml


ROOT = Path(__file__).resolve().parents[1]
PROFILES = ROOT / "mymill_feeds/profiles/intent"
TABLES = ROOT / "crates/chipwise-feeds/src/tables"


@pytest.mark.parametrize("table", ["intent_presets", "coolant_effects"])
def test_embedded_table_matches_profile(table):
    profile = yaml.safe_load((PROFILES / f"{table}.yml").read_text(encoding="utf-8"))
    embedded = json.loads((TABLES / f"{table}.json").read_text(encoding="utf-8"))
    assert profile == embedded

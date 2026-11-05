"""Profiles in the config checkout override built-ins by name; stale copies are named."""
from dataclasses import replace
from pathlib import Path

import pytest

from mymill_feeds.calculator import calculate
from mymill_feeds.models import Range
from mymill_feeds.profiles import (
    builtin_override_notes,
    clear_profile_cache,
    load_machine_profile,
    load_material_profile,
    load_strategy_profile,
    load_tool_profile,
)
from mymill_feeds.repository import RepositoryError, YamlRepository

BUILTIN_PROFILES = Path(__file__).parent.parent / "mymill_feeds" / "profiles"


@pytest.fixture
def config_root(monkeypatch, tmp_path):
    clear_profile_cache()
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    yield tmp_path
    clear_profile_cache()


def _write_profile(root: Path, kind: str, name: str, text: str) -> Path:
    path = root / "mymill_feeds" / "profiles" / kind / f"{name}.yaml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


def test_test_config_uses_the_corrected_builtin_stainless_and_cast_iron():
    stainless = load_material_profile("stainless_steel")
    assert stainless.unit_power_kw_per_cm3_min == pytest.approx(0.0757)
    assert stainless.chip_thickness_exponent == pytest.approx(0.21)
    assert load_material_profile("cast_iron").chip_thickness_exponent == pytest.approx(0.28)
    assert builtin_override_notes(material=stainless) == []


def test_a_different_external_copy_is_named_with_its_differences(config_root):
    builtin = (BUILTIN_PROFILES / "materials" / "stainless_steel.yaml").read_text()
    stale = builtin.replace("unit_power_kw_per_cm3_min: 0.0757", "unit_power_kw_per_cm3_min: 0.055")
    stale = stale.replace("chip_thickness_exponent: 0.21\n", "")
    path = _write_profile(config_root, "materials", "stainless_steel", stale)
    material = load_material_profile("stainless_steel")
    assert material.unit_power_kw_per_cm3_min == pytest.approx(0.055)
    [note] = builtin_override_notes(material=material)
    assert str(path) in note
    assert "unit power 0.055 (built-in 0.0757)" in note
    assert "chip-thickness exponent 0.25 (built-in 0.21)" in note
    assert "Delete that file" in note


def test_an_identical_copy_or_a_profile_without_builtin_gives_no_note(config_root):
    builtin = (BUILTIN_PROFILES / "materials" / "aluminum.yaml").read_text()
    _write_profile(config_root, "materials", "aluminum", builtin.replace("description:", "description: Local copy."))
    _write_profile(config_root, "materials", "test_alloy", builtin.replace("name: aluminum", "name: test_alloy"))
    assert builtin_override_notes(material=load_material_profile("aluminum")) == []
    assert builtin_override_notes(material=load_material_profile("test_alloy")) == []


def test_strategy_without_policy_matches_builtin_that_infers_the_same_policy(config_root):
    builtin = (BUILTIN_PROFILES / "strategies" / "adaptive_roughing.yaml").read_text()
    lines = [line for line in builtin.splitlines() if not line.startswith("deflection_policy")]
    _write_profile(config_root, "strategies", "adaptive_roughing", "\n".join(lines) + "\n")
    assert builtin_override_notes(strategy=load_strategy_profile("adaptive_roughing")) == []


def test_family_adjustment_for_unknown_material_is_named(config_root):
    builtin = (BUILTIN_PROFILES / "tool_families" / "drill.yaml").read_text()
    stale = builtin.replace(
        "material_adjustments:\n",
        "material_adjustments:\n  steel:\n    surface_speed_scale: 1.0\n    chipload_scale: 1.0\n",
    )
    assert stale != builtin
    _write_profile(config_root, "tool_families", "drill", stale)
    notes = builtin_override_notes(tool_family="drill")
    assert any("differ in material adjustments" in note for note in notes)
    assert any("material adjustments for steel" in note and "never applied" in note for note in notes)


def test_calculation_warnings_carry_the_note(config_root):
    builtin = (BUILTIN_PROFILES / "materials" / "aluminum.yaml").read_text()
    _write_profile(config_root, "materials", "aluminum",
                   builtin.replace("unit_power_kw_per_cm3_min: 0.015017", "unit_power_kw_per_cm3_min: 0.02"))
    outcome = calculate(
        load_machine_profile("tormach_770"), load_tool_profile("hss_3_8_3fl"),
        load_material_profile("aluminum"), load_strategy_profile("standard"),
        doc_mm=Range(1.0, 3.0), woc_mm=Range(1.0, 4.0), restarts=4,
    )
    assert any("Using material 'aluminum'" in warning for warning in outcome.warnings)


def test_repository_reads_builtins_and_saves_overrides_in_the_config_checkout(config_root):
    repo = YamlRepository(root=config_root)
    assert "stainless_steel" in repo.list_materials()
    assert "drill" in repo.list_tool_families()
    assert "adaptive_roughing" in repo.list_strategies()
    builtin = repo.get_material("stainless_steel")
    assert builtin.unit_power_kw_per_cm3_min == pytest.approx(0.0757)
    assert not repo.is_override("materials", "stainless_steel")

    repo.save_material("stainless_steel", replace(builtin, unit_power_kw_per_cm3_min=0.07))
    assert (config_root / "mymill_feeds/profiles/materials/stainless_steel.yaml").is_file()
    assert repo.is_override("materials", "stainless_steel")
    assert load_material_profile("stainless_steel").unit_power_kw_per_cm3_min == pytest.approx(0.07)

    repo.delete_material("stainless_steel")
    assert repo.get_material("stainless_steel").unit_power_kw_per_cm3_min == pytest.approx(0.0757)
    assert load_material_profile("stainless_steel").unit_power_kw_per_cm3_min == pytest.approx(0.0757)
    with pytest.raises(RepositoryError, match="built-in chipwise material profile"):
        repo.delete_material("stainless_steel")

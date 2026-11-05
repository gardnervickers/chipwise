"""Parsed profiles are cached, and an edited or replaced file is read again."""
import os
from pathlib import Path

import pytest

from mymill_feeds import profiles
from mymill_feeds.profiles import clear_profile_cache, load_material_profile, load_tool_family_profile
from mymill_feeds.repository import YamlRepository


@pytest.fixture
def counted_yaml(monkeypatch):
    clear_profile_cache()
    calls = []
    original = profiles._load_yaml

    def counting(path):
        calls.append(str(path))
        return original(path)

    monkeypatch.setattr(profiles, "_load_yaml", counting)
    yield calls
    clear_profile_cache()


def _material(unit_power: str) -> str:
    return (
        "name: test_alloy\n"
        f"unit_power_kw_per_cm3_min: {unit_power}\n"
        "tooling:\n"
        "  carbide:\n"
        "    surface_speed_m_min: {min: 100.0, max: 200.0}\n"
        "    chipload_ratio: {min: 0.005, max: 0.010}\n"
    )


def _external_root(monkeypatch, tmp_path: Path) -> Path:
    folder = tmp_path / "mymill_feeds" / "profiles" / "materials"
    folder.mkdir(parents=True)
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(tmp_path))
    return folder


def test_second_load_reuses_the_parsed_profile(counted_yaml):
    first = load_tool_family_profile("flat_endmill")
    second = load_tool_family_profile("flat_endmill")
    assert second is first
    assert len(counted_yaml) == 1


def test_edited_file_is_read_again(monkeypatch, tmp_path, counted_yaml):
    path = _external_root(monkeypatch, tmp_path) / "test_alloy.yaml"
    path.write_text(_material("0.020"))
    assert load_material_profile("test_alloy").unit_power_kw_per_cm3_min == pytest.approx(0.020)
    path.write_text(_material("0.0305"))
    assert load_material_profile("test_alloy").unit_power_kw_per_cm3_min == pytest.approx(0.0305)
    assert len(counted_yaml) == 2


def test_replaced_file_with_same_size_and_time_is_read_again(monkeypatch, tmp_path, counted_yaml):
    folder = _external_root(monkeypatch, tmp_path)
    path = folder / "test_alloy.yaml"
    path.write_text(_material("0.020"))
    stat = path.stat()
    assert load_material_profile("test_alloy").unit_power_kw_per_cm3_min == pytest.approx(0.020)
    # An editor that saves through a temporary file replaces the inode; keep
    # size and modification time identical so only the inode tells them apart.
    replacement = folder / ".test_alloy.yaml.tmp"
    replacement.write_text(_material("0.030"))
    os.utime(replacement, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    os.replace(replacement, path)
    assert load_material_profile("test_alloy").unit_power_kw_per_cm3_min == pytest.approx(0.030)


def test_new_external_profile_shadows_a_cached_builtin(monkeypatch, tmp_path, counted_yaml):
    assert load_material_profile("aluminum").unit_power_kw_per_cm3_min == pytest.approx(0.015017)
    folder = _external_root(monkeypatch, tmp_path)
    (folder / "aluminum.yaml").write_text(_material("0.040").replace("test_alloy", "aluminum"))
    assert load_material_profile("aluminum").unit_power_kw_per_cm3_min == pytest.approx(0.040)


def test_repository_save_is_seen_by_the_next_load(monkeypatch, tmp_path, counted_yaml):
    path = _external_root(monkeypatch, tmp_path) / "test_alloy.yaml"
    path.write_text(_material("0.020"))
    material = load_material_profile("test_alloy")
    repository = YamlRepository(root=tmp_path)
    from dataclasses import replace
    repository.save_material("test_alloy", replace(material, unit_power_kw_per_cm3_min=0.025))
    assert load_material_profile("test_alloy").unit_power_kw_per_cm3_min == pytest.approx(0.025)


def test_a_search_finds_the_tool_family_profile_once(monkeypatch):
    from mymill_feeds import engine
    from mymill_feeds.models import CutConstraints, Range, RecommendationRequest, ToolProfile
    from mymill_feeds.profiles import load_machine_profile

    lookups = []

    def counting(name):
        lookups.append(name)
        return load_tool_family_profile(name)

    monkeypatch.setattr(engine, "load_tool_family_profile", counting)
    tool = ToolProfile(name="6 mm", family="flat_endmill", tool_material="carbide", diameter_mm=6.0, flutes=3,
                       stickout_mm=20.0)
    request = RecommendationRequest(
        machine=load_machine_profile("mymill"), tool=tool, material=load_material_profile("aluminum"),
        constraints=CutConstraints(doc_mm=Range.fixed(6.0), woc_mm=Range.fixed(0.6),
                                   surface_speed_m_min=Range(60.0, 80.0), chipload_mm=Range(0.02, 0.05)),
        restarts=2)
    engine.recommend_cut(request)
    assert lookups == ["flat_endmill"]
    # Outside a search each evaluation looks the profile up, so an edit shows at once.
    engine.evaluate_cut(request, surface_speed_m_min=70.0, chipload_mm=0.03, woc_mm=0.6, doc_mm=6.0)
    engine.evaluate_cut(request, surface_speed_m_min=70.0, chipload_mm=0.03, woc_mm=0.6, doc_mm=6.0)
    assert lookups == ["flat_endmill"] * 3

from __future__ import annotations

import shutil
from pathlib import Path

import pytest
from textual.widgets import DataTable, Input, Select

from mymill_feeds.models import MachineProfile, MaterialProfile, Range, ToolFamilyProfile, ToolProfile, ToolingRecommendation
from mymill_feeds.repository import ReferentialIntegrityError, YamlRepository
from mymill_feeds.session import SessionState, load_session, save_session
from mymill_feeds.tui import CalculatorPane, MaterialEditor, MymillFeedsTui, ToolEditor, ToolFamilyEditor


REPO_ROOT = Path("/Users/gardnervickers/src/github.com/gardnervickers/mymill")


def _workspace_copy(tmp_path: Path) -> Path:
    shutil.copytree(REPO_ROOT / "mymill_feeds", tmp_path / "mymill_feeds")
    return tmp_path


def test_repository_machine_crud(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    machine = MachineProfile(
        name="test_machine",
        min_rpm=500,
        max_rpm=6000,
        peak_torque_rpm=3000,
        max_feed_mm_min=4000,
        spindle_power_kw=0.8,
    )
    repo.save_machine("test_machine", machine)
    assert repo.get_machine("test_machine").max_rpm == 6000

    repo.duplicate_machine("test_machine", "test_machine_copy")
    copied = repo.get_machine("test_machine_copy")
    assert copied.spindle_power_kw == 0.8

    repo.delete_machine("test_machine_copy")
    assert "test_machine_copy" not in repo.list_machines()


def test_repository_tool_crud_and_duplicate(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    tool = ToolProfile(
        name="Test Tool",
        tool_id="test_tool",
        family="flat_endmill",
        tool_material="carbide",
        diameter_mm=6.0,
        flutes=3,
        stickout_mm=18.0,
    )
    repo.save_tool("test_tool", tool)
    assert repo.get_tool("test_tool").name == "Test Tool"

    repo.duplicate_tool("test_tool", "test_tool_copy")
    assert repo.get_tool("test_tool_copy").tool_id == "test_tool_copy"

    repo.delete_tool("test_tool_copy")
    assert "test_tool_copy" not in repo.list_tools()


def test_repository_blocks_referenced_family_delete(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    with pytest.raises(ReferentialIntegrityError):
        repo.delete_tool_family("flat_endmill")


def test_repository_blocks_referenced_material_delete(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    with pytest.raises(ReferentialIntegrityError):
        repo.delete_material("aluminum")


def test_repository_tool_family_crud(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    family = ToolFamilyProfile(name="test_family", geometry="flat")
    repo.save_tool_family("test_family", family)
    assert repo.get_tool_family("test_family").geometry == "flat"

    repo.duplicate_tool_family("test_family", "test_family_copy")
    assert repo.get_tool_family("test_family_copy").name == "test_family_copy"

    repo.delete_tool_family("test_family_copy")
    assert "test_family_copy" not in repo.list_tool_families()


def test_repository_material_crud(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)

    material = MaterialProfile(
        name="plastic",
        unit_power_kw_per_cm3_min=0.01,
        description="Test material",
        tooling={
            "carbide": ToolingRecommendation(Range(100.0, 150.0), Range(0.002, 0.004)),
            "hss": ToolingRecommendation(Range(50.0, 80.0), Range(0.001, 0.003)),
        },
    )
    repo.save_material("plastic", material)
    assert repo.get_material("plastic").description == "Test material"
    repo.delete_material("plastic")
    assert "plastic" not in repo.list_materials()


def test_repository_slugify() -> None:
    repo = YamlRepository(REPO_ROOT)
    assert repo.slugify("My New Tool") == "my_new_tool"


def test_session_save_and_restore(tmp_path: Path) -> None:
    session_path = tmp_path / ".mymill-feeds-session.yaml"
    session = SessionState(tool_id="speed_tiger_1_4_3fl", material_id="aluminum", doc_min="3.0", doc_max="3.0")

    save_session(session, session_path)
    loaded = load_session(session_path)

    assert loaded.tool_id == "speed_tiger_1_4_3fl"
    assert loaded.doc_min == "3.0"
    assert loaded.doc_max == "3.0"


def test_session_invalid_yaml_falls_back_to_default(tmp_path: Path) -> None:
    session_path = tmp_path / ".mymill-feeds-session.yaml"
    session_path.write_text(":\n", encoding="utf-8")

    loaded = load_session(session_path)

    assert loaded.tool_id == ""
    assert loaded.machine_id == "mymill"


@pytest.mark.asyncio
async def test_tui_launch_restores_session(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    session_path = workspace / ".mymill-feeds-session.yaml"
    session = SessionState(
        machine_id="mymill",
        tool_id="speed_tiger_1_4_3fl",
        material_id="aluminum",
        strategy_id="adaptive_roughing",
        doc_min="2.0",
        doc_max="2.0",
        woc_min="1.0",
        woc_max="1.0",
    )
    save_session(session, session_path)

    app = MymillFeedsTui(repo=repo, session_path=session_path)
    async with app.run_test() as pilot:
        await pilot.pause()
        calc = app.query_one(CalculatorPane)
        assert calc.session.tool_id == "speed_tiger_1_4_3fl"
        tool_label = str(app.query_one("#calc-tool").label)
        assert "T22" in tool_label
        assert "6.350 mm" in tool_label
        assert "3F" in tool_label
        assert str(app.query_one("#calc-strategy").label) == "Mode: Adaptive Roughing"


@pytest.mark.asyncio
async def test_tui_calculate_and_persist_session(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    session_path = workspace / ".mymill-feeds-session.yaml"
    session = SessionState(
        machine_id="mymill",
        tool_id="speed_tiger_1_4_3fl",
        material_id="aluminum",
        strategy_id="adaptive_roughing",
        doc_min="2.0",
        doc_max="2.0",
        woc_min="1.0",
        woc_max="1.0",
    )
    app = MymillFeedsTui(repo=repo, session=session, session_path=session_path)
    async with app.run_test() as pilot:
        app.query_one(CalculatorPane).calculate_current()
        await pilot.pause()
        result_text = str(app.query_one("#calc-result").renderable)
        assert "RPM:" in result_text
    restored = load_session(session_path)
    assert restored.tool_id == "speed_tiger_1_4_3fl"
    assert restored.strategy_id == "adaptive_roughing"


@pytest.mark.asyncio
async def test_tui_tool_editor_create_and_use_tool(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    session_path = workspace / ".mymill-feeds-session.yaml"
    app = MymillFeedsTui(repo=repo, session=SessionState(tool_id="speed_tiger_1_4_3fl"), session_path=session_path)

    async with app.run_test() as pilot:
        await pilot.pause()
        app.open_tab("tools")
        editor = app.query_one(ToolEditor)
        assert isinstance(app.query_one("#tools-table"), DataTable)

        await editor.create_record()
        editor.query_one("#tools-name", Input).value = "Test UI Tool"
        editor.query_one("#tools-family", Select).value = "flat_endmill"
        editor.query_one("#tools-tool-material", Input).value = "carbide"
        editor.query_one("#tools-diameter", Input).value = "6.35"
        editor.query_one("#tools-flutes", Input).value = "3"
        editor.query_one("#tools-stickout", Input).value = "20.0"
        editor.query_one("#tools-deflection", Input).value = "0.02"
        editor.save_current()

        assert "test_ui_tool" in repo.list_tools()

        app.open_tab("calculator")
        calc = app.query_one(CalculatorPane)
        calc.session.tool_id = "test_ui_tool"
        calc.refresh_catalogs()
        calc.calculate_current(silent=True)
        result_text = str(app.query_one("#calc-result").renderable)
        assert "RPM:" in result_text


@pytest.mark.asyncio
async def test_tui_material_and_family_editors_use_tables(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    app = MymillFeedsTui(repo=repo, session=SessionState())

    async with app.run_test() as pilot:
        await pilot.pause()

        app.open_tab("materials")
        material_editor = app.query_one(MaterialEditor)
        assert isinstance(app.query_one("#materials-table"), DataTable)
        assert material_editor.current_id in repo.list_materials()

        app.open_tab("families")
        family_editor = app.query_one(ToolFamilyEditor)
        assert isinstance(app.query_one("#tool_families-table"), DataTable)
        assert family_editor.current_id in repo.list_tool_families()


@pytest.mark.asyncio
async def test_tui_blank_material_draft_is_discarded_on_row_change(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    app = MymillFeedsTui(repo=repo, session=SessionState())

    async with app.run_test() as pilot:
        await pilot.pause()
        app.open_tab("materials")
        editor = app.query_one(MaterialEditor)
        original_id = editor.current_id

        await editor.create_record()
        assert editor.creating is True
        assert editor.current_id == editor._draft_row_key()

        editor.maybe_commit_current()
        editor.current_id = original_id
        editor.refresh_choices()
        await pilot.pause()

        assert editor.creating is False
        assert editor.current_id == original_id


@pytest.mark.asyncio
async def test_tui_material_editor_saves_explicitly(tmp_path: Path) -> None:
    workspace = _workspace_copy(tmp_path)
    repo = YamlRepository(workspace)
    app = MymillFeedsTui(repo=repo, session=SessionState())

    async with app.run_test() as pilot:
        await pilot.pause()
        app.open_tab("materials")
        editor = app.query_one(MaterialEditor)

        await editor.create_record()
        editor.query_one("#materials-record-id", Input).value = "wax"
        editor.query_one("#materials-description", Input).value = "Machinable wax"
        editor.query_one("#materials-unit-power", Input).value = "0.005"
        editor.query_one("#materials-hss-surface-min", Input).value = "50"
        editor.query_one("#materials-hss-surface-max", Input).value = "100"
        editor.query_one("#materials-hss-chip-min", Input).value = "0.002"
        editor.query_one("#materials-hss-chip-max", Input).value = "0.004"
        editor.query_one("#materials-carbide-surface-min", Input).value = "100"
        editor.query_one("#materials-carbide-surface-max", Input).value = "200"
        editor.query_one("#materials-carbide-chip-min", Input).value = "0.005"
        editor.query_one("#materials-carbide-chip-max", Input).value = "0.010"
        editor.save_current()
        await pilot.pause()

        assert "wax" in repo.list_materials()

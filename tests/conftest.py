"""Tests use frozen fixtures, never the live machine configuration."""
from pathlib import Path
import pytest

@pytest.fixture(autouse=True)
def isolated_machine_config(monkeypatch):
    monkeypatch.setenv("FUSION_CAM_CONFIG_ROOT", str(Path(__file__).parent / "fixtures/mill-config"))

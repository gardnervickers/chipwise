"""Exercise try-out workspace selection without starting a server."""

from pathlib import Path
from runpy import run_path

import pytest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/tryout-refresh.py"
workspace_path = run_path(str(SCRIPT))["workspace_path"]


@pytest.mark.parametrize(
    ("port", "override", "expected"),
    [(8792, None, "home/chipwise-jobs"),
     (8799, None, "checkout/.cache/chipwise-tryout/8799/jobs"),
     (8792, "custom-jobs", "custom-jobs"),
     (8799, "custom-jobs", "custom-jobs")],
)
def test_workspace_selection(tmp_path, monkeypatch, port, override, expected):
    monkeypatch.setattr(Path, "home", lambda: tmp_path / "home")
    state = tmp_path / "checkout/.cache/chipwise-tryout" / str(port)
    explicit = tmp_path / override if override else None

    workspace = workspace_path(port, state, explicit)

    assert workspace == (tmp_path / expected).resolve()
    assert not workspace.exists()

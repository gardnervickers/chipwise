from __future__ import annotations

from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

import yaml

from .profiles import config_root


DEFAULT_SESSION_FILE = ".mymill-feeds-session.yaml"


@dataclass
class SessionState:
    machine_id: str = "mymill"
    tool_id: str = ""
    material_id: str = "aluminum"
    strategy_id: str = "standard"
    doc_min: str = "1.0"
    doc_max: str = "4.0"
    woc_min: str = "0.5"
    woc_max: str = "2.0"
    use_surface_speed_defaults: bool = True
    surface_speed_min: str = ""
    surface_speed_max: str = ""
    use_chipload_defaults: bool = True
    chipload_min: str = ""
    chipload_max: str = ""
    max_deflection_mode: str = "tool_default"
    max_deflection_custom: str = ""
    rpm_cap: str = ""


def default_session_path() -> Path:
    return config_root() / DEFAULT_SESSION_FILE


def load_session(path: Path | None = None) -> SessionState:
    session_path = path or default_session_path()
    if not session_path.exists():
        return SessionState()
    try:
        with session_path.open("r", encoding="utf-8") as handle:
            data = yaml.safe_load(handle) or {}
    except yaml.YAMLError:
        return SessionState()

    values = asdict(SessionState())
    for key in values:
        if key in data:
            values[key] = data[key]
    return SessionState(**values)


def save_session(session: SessionState, path: Path | None = None) -> None:
    session_path = path or default_session_path()
    with session_path.open("w", encoding="utf-8") as handle:
        yaml.safe_dump(asdict(session), handle, sort_keys=False, default_flow_style=False)

"""Fusion tool types, and the chipwise tool family each one is calculated as.

Shared by the engine's tool import (recipe_cli._tool_from_record) and the
Fusion add-in, which loads this file by path, so it imports nothing from the
package. A type maps to a family, or to None when no load model fits the tool:
the palette then tunes the operation's existing feeds (baseline mode) and the
recipe generator skips the tool with a note. The family comes from the type
alone, never from the tool's name or description.
"""
from __future__ import annotations

import math

# Every tool type in Fusion's "Supported tools reference", lowercased as its
# tool library JSON spells them ("flat end mill", "tap right hand"). Chamfer
# mills are listed under both of the names Fusion gives them.
FUSION_TOOL_TYPES: dict[str, str | None] = {
    # Milling
    "flat end mill": "flat_endmill",
    "bull nose end mill": "bullnose_endmill",
    "ball end mill": "ball_endmill",
    "face mill": "face_mill",
    "chamfer mill": "chamfer_mill",
    "engrave/chamfer mill": "chamfer_mill",
    "tapered mill": None,
    "radius mill": None,
    "dovetail mill": None,
    "lollipop mill": None,
    "slot mill": None,
    # Thread operations calculate a thread mill themselves (holemaking.py).
    "thread mill": None,
    "circle segment barrel": None,
    "circle segment lens": None,
    "circle segment oval": None,
    "circle segment taper": None,
    # Hole making. Tapping cycles calculate taps themselves. A center drill's
    # speed belongs to its pilot and its load to the 60 degree countersink,
    # neither of which the spot drill model has.
    "drill": "drill",
    "spot drill": "spot_drill",
    "center drill": None,
    "boring bar": None,
    "counter bore": None,
    "counter sink": None,
    "reamer": None,
    "tap right hand": None,
    "tap left hand": None,
    # Turning, cutting, probing, holders and depositing.
    "turning general": None,
    "turning boring": None,
    "turning grooving": None,
    "turning threading": None,
    "waterjet": None,
    "laser cutter": None,
    "plasma cutter": None,
    "probe": None,
    "holder": None,
    "electric arc wire": None,
    "laser powder": None,
    "laser wire": None,
}

TAP_TYPES = frozenset({"tap right hand", "tap left hand"})
THREAD_MILL = "thread mill"

# Chipwise's own family names are accepted as types too (catalog records).
FAMILIES = frozenset(family for family in FUSION_TOOL_TYPES.values() if family) | {"single_flute_endmill"}

# The families the palette calculates. Ball and chamfer mills have a load
# model in the engine but not yet the palette's engagement, so the palette
# tunes their operations' feeds.
PALETTE_FAMILIES = frozenset({
    "flat_endmill", "single_flute_endmill", "bullnose_endmill", "face_mill", "drill", "spot_drill",
})
END_MILL_FAMILIES = frozenset({"flat_endmill", "single_flute_endmill", "bullnose_endmill"})

# Helix angle to assume when the tool library has none. End mills and drills
# commonly have about 30 degrees, chamfer mills and spot drills straight
# flutes. A face mill's inserts get the load model's neutral 14 degrees, so
# neither a helix credit nor a penalty.
DEFAULT_HELIX_ANGLE_DEG = {
    "flat_endmill": 30.0,
    "single_flute_endmill": 30.0,
    "bullnose_endmill": 30.0,
    "ball_endmill": 30.0,
    "chamfer_mill": 0.0,
    "face_mill": 14.0,
    "drill": 30.0,
    "spot_drill": 0.0,
}


class UnmodeledToolType(ValueError):
    """A known Fusion tool type that no chipwise load model fits."""


def normalized_type(tool_type) -> str:
    """A tool type as the table spells it: lowercase, single spaces."""
    return " ".join(str(tool_type or "").lower().split())


def tool_family(tool_type, *, flutes: int | None = None, corner_radius_mm: float | None = None) -> str:
    """The chipwise family for a Fusion tool type or a chipwise family name.

    A flat end mill with a corner radius is a bull nose, and one with a single
    flute a single-flute end mill. Raises UnmodeledToolType for a type with no
    load model and ValueError for a type the table does not list, so a new
    type is added to FUSION_TOOL_TYPES deliberately rather than guessed.
    """
    kind = normalized_type(tool_type)
    if not kind:
        raise ValueError("tool has no type")
    if kind in FAMILIES:
        family = kind
    elif kind in FUSION_TOOL_TYPES:
        family = FUSION_TOOL_TYPES[kind]
        if family is None:
            raise UnmodeledToolType(f"no load model for Fusion tool type '{kind}'")
    else:
        raise ValueError(f"tool type '{kind}' is not in chipwise's table of Fusion tool types")
    if family == "flat_endmill":
        if corner_radius_mm is not None and corner_radius_mm > 0:
            return "bullnose_endmill"
        if flutes == 1:
            return "single_flute_endmill"
    return family


def palette_family(tool: dict) -> str | None:
    """The family the palette calculates a Fusion tool (its JSON) as, or None to tune its feeds."""
    geometry = tool.get("geometry") or {}

    def number(key):
        value = geometry.get(key)
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
            return None
        return value

    try:
        family = tool_family(tool.get("type"), flutes=number("NOF"), corner_radius_mm=number("RE"))
    except ValueError:
        return None
    return family if family in PALETTE_FAMILIES else None

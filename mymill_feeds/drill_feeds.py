"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import dataclass

from .models import Range, ToolProfile
from .native_backend import _plain, invoke, native


@native
def minimum_drill_chip_per_lip_mm() -> float:
    ...


class MissingDrillFeed(ValueError):
    """The drill feed table has no row for this material and drill material."""


@dataclass(frozen=True)
class DrillFeed:
    feed_per_rev_mm: Range
    # Where the range comes from, for warnings: "RedLine's HSS drill feeds for
    # a 6.35 mm drill in steel_1018 (1/8-1/4 in band, medium to heavy)".
    description: str
    reference: str

    def text(self) -> str:
        feed = self.feed_per_rev_mm
        values = f"{feed.minimum:.3f}" if feed.is_fixed else f"{feed.minimum:.3f}-{feed.maximum:.3f}"
        return f"{values} mm/rev ({self.description})"


@native
def drill_feed_floor(tool: ToolProfile) -> float:
    ...


@native
def generic_drill_feed(tool: ToolProfile, material_name: str) -> DrillFeed:
    ...


def slowed_feed_reason(result) -> str:
    """Which machine limit holds a drill's feed below its feed data, for warnings."""
    return invoke("slowed_feed_reason", {"result": _plain(vars(result))}, str)

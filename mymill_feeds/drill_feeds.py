"""Generic drill feeds per revolution by diameter, from RedLine's drill tables.

HSS drills take the feed band for their diameter at the light, medium or heavy
rate RedLine gives the material. Carbide drills take its general-purpose
carbide feed per lip at five diameters, interpolated between them. A drill
smaller than a table's first size takes feeds in proportion to its diameter.
Both tables are in the drills technical information that the drilling speed
table cites. The feeds are for twist drills; spot drills have no table.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from functools import lru_cache
from importlib import resources

import yaml

from .models import Range, ToolProfile

INCH_MM = 25.4
# The thinnest drill chip per lip a feed range may reach. Below about this the
# lips rub instead of cutting (the engine's Kienzle floor is the same 0.02 mm).
MIN_DRILL_CHIP_PER_LIP_MM = 0.02
RATE_NAMES = {"L": "light", "M": "medium", "H": "heavy"}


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


def drill_feed_floor(tool: ToolProfile) -> float:
    """Feed per revolution that gives MIN_DRILL_CHIP_PER_LIP_MM on each lip."""
    from .engine import DEFAULT_DRILL_POINT_ANGLE_DEG

    half_point = math.radians((tool.included_angle_deg or DEFAULT_DRILL_POINT_ANGLE_DEG) / 2)
    return MIN_DRILL_CHIP_PER_LIP_MM * max(tool.flutes, 1) / math.sin(half_point)


def generic_drill_feed(tool: ToolProfile, material_name: str) -> DrillFeed:
    """Feed per revolution for a twist drill of this diameter, lip count and tool material."""
    if tool.family != "drill":
        raise MissingDrillFeed(f"the drill feed table covers twist drills, not {tool.family}")
    data = _drill_feed_data()
    tool_material, material_name = tool.tool_material.lower(), material_name.lower()
    table = data.get(tool_material)
    if table is None or material_name not in table["materials"]:
        raise MissingDrillFeed(f"no generic drill feed for {material_name} with {tool_material} drills")
    diameter_in = tool.diameter_mm / INCH_MM
    # The tables are for two-lip drills: per lip is half the feed per revolution.
    lips = max(tool.flutes, 1)
    if tool_material == "hss":
        band = next((i for i, upper in enumerate(table["band_upper_in"])
                     if upper is None or diameter_in <= upper + 1e-9), len(table["band_upper_in"]) - 1)
        code = table["materials"][material_name]
        names = [RATE_NAMES[part] for part in code.split("-")]
        scale = min(1.0, diameter_in / table["smallest_in"])
        low = table["rates"][names[0]][band][0] * scale
        high = table["rates"][names[-1]][band][1] * scale
        per_lip_in = Range(low / 2, high / 2)
        rate = names[0] if len(names) == 1 else f"{names[0]} to {names[-1]}"
        scaled = " scaled down to the diameter" if scale < 1.0 else ""
        description = (f"RedLine's HSS drill feeds for a {tool.diameter_mm:g} mm drill in {material_name}, "
                       f"{table['band_labels'][band]} band{scaled}, {rate}")
    else:
        values = table["materials"][material_name]
        diameters = table["diameters_in"][:len(values)]
        value = _interpolated(diameter_in, diameters, values)
        per_lip_in = Range.fixed(value)
        description = f"RedLine's general-purpose carbide drill feed for a {tool.diameter_mm:g} mm drill in {material_name}"
    feed = Range(per_lip_in.minimum * INCH_MM * lips, per_lip_in.maximum * INCH_MM * lips)
    return DrillFeed(feed_per_rev_mm=feed, description=description, reference=data["references"][tool_material])


def slowed_feed_reason(result) -> str:
    """Which machine limit holds a drill's feed below its feed data, for warnings."""
    use = result.constraint_utilization
    if use.get("torque", 0.0) >= 0.99:
        return f"to keep within the spindle's torque ({result.torque_nm:.2f} of {result.available_torque_nm:.2f} N m)"
    if use.get("power", 0.0) >= 0.99:
        return f"to keep within the spindle's power ({result.power_kw:.2f} kW)"
    if use.get("thrust", 0.0) >= 0.99 and result.thrust_force_n is not None:
        return f"to keep within the machine's thrust limit ({result.thrust_force_n:.0f} N)"
    return "to keep within the machine's limits"


def _interpolated(x: float, xs: list[float], ys: list[float]) -> float:
    """Proportional to x below the first point, linear between points, held past the last."""
    if x <= xs[0]:
        return ys[0] * x / xs[0]
    for (x0, y0), (x1, y1) in zip(zip(xs, ys), zip(xs[1:], ys[1:])):
        if x <= x1:
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    return ys[-1]


@lru_cache(maxsize=1)
def _drill_feed_data() -> dict:
    path = resources.files("mymill_feeds") / "data" / "generic_drilling_feeds.yaml"
    return yaml.safe_load(path.read_text(encoding="utf-8"))

"""Synthetic force laws for offline evaluation of native engagement samples.

Coefficients use N/mm². Radii use mm. Modal feeds and spindle speeds use
mm/min and rev/min. Each model names its output metric. Geometry, material
coefficients and a spindle-phase assumption are separate inputs.
"""
from bisect import bisect_right
from dataclasses import dataclass
import math


def _nonnegative(value, name):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or value < 0:
        raise ValueError(f"{name} must be finite and nonnegative")
    return value


def _positive(value, name):
    if _nonnegative(value, name) == 0:
        raise ValueError(f"{name} must be positive")
    return value


def _feed_per_rev(segment):
    if segment.get("spindle_direction") != "cw":
        raise ValueError("force model requires clockwise spindle rotation")
    return _positive(segment.get("feed_mm_min"), "feed") / _positive(segment.get("spindle_rpm"), "rpm")


def _area(reading):
    if reading.get("status") != "ok":
        raise ValueError("force requires known engagement")
    area = _nonnegative(reading.get("sweptAreaMm2"), "swept area")
    rapid = reading.get("rapid")
    if type(rapid) is not bool or (rapid and (reading.get("rapidContact") is not False or area != 0)):
        raise ValueError("rapid contact or unknown clearance")
    if not rapid and reading.get("rapidContact") is True:
        raise ValueError("contradictory rapid contact")
    return area


def _sectors(reading, area):
    records = reading.get("sectors")
    if not isinstance(records, list):
        raise ValueError("force law requires detailed engagement sectors")
    previous = -180.0
    result = []
    volume = 0.0
    for sector in records:
        lo, hi = sector["startDeg"], sector["endDeg"]
        if not (previous - 1e-9 <= lo < hi <= 180 + 1e-9):
            raise ValueError("invalid angular intervals in detailed engagement")
        depth = _nonnegative(sector["depthMm"], "sector depth")
        flux = _nonnegative(sector["sweptAreaMm2PerRad"], "sector flux")
        volume += flux * math.radians(hi - lo)
        if depth or flux:
            result.append((lo, hi, depth, flux))
        previous = hi
    if not math.isclose(volume, area, rel_tol=1e-8, abs_tol=1e-10):
        raise ValueError("sector flux does not integrate to reported swept area")
    return result


def _flat_row(tool, advance, depth):
    if tool.get("shape") != "flat":
        raise ValueError("row proof requires a flat end mill")
    radius = _positive(tool.get("radius"), "tool radius")
    if not 0 <= advance <= 2 * radius or not 0 < depth <= _positive(tool.get("fluteLength"), "flute length"):
        raise ValueError("unsupported row immersion")
    # max cos(theta) on the leading arc left by a parallel full-span pass.
    return math.sqrt(1 - max(0.0, 1.0 - advance / radius) ** 2)


@dataclass(frozen=True)
class StraightFluteShear:
    """Two opposed straight teeth, flat tip, lateral feed, zero axial force.

    For a cutting flute at angle theta from the feed, chip section is local
    axial depth times feed per tooth times cos(theta). Only one tooth can
    cut on the open leading half. Use the largest cosine in each measured bin.
    """
    tangential_n_mm2: float = 1000.0
    radial_n_mm2: float = 300.0
    name = "straight-shear"
    metric = "peak resultant force"
    requires_detail = True

    def __post_init__(self):
        _positive(self.tangential_n_mm2, "tangential coefficient")
        _nonnegative(self.radial_n_mm2, "radial coefficient")

    def evaluate(self, reading, segment, tool):
        area = _area(reading)
        if area == 0:
            return 0.0
        if tool.get("shape") != "flat" or reading["motion"] != "lateral" or reading["endContactFraction"] != 0:
            raise ValueError("straight-flute shear supports lateral flat-end flank cutting")
        scale = math.hypot(self.tangential_n_mm2, self.radial_n_mm2) * _feed_per_rev(segment) / 2
        peak = 0.0
        for lo, hi, depth, _ in _sectors(reading, area):
            if lo < -90.0000001 or hi > 90.0000001 or depth == 0:
                raise ValueError("straight-flute shear requires leading peripheral contact")
            closest = min(max(0.0, lo), hi)
            peak = max(peak, depth * math.cos(math.radians(closest)) * scale)
        return peak

    def row_bound(self, segment, tool, advance, depth):
        cosine = _flat_row(tool, advance, depth)
        magnitude = math.hypot(self.tangential_n_mm2, self.radial_n_mm2)
        return magnitude * _feed_per_rev(segment) * depth * cosine / 2


@dataclass(frozen=True)
class SpecificEnergy:
    """Cycle-mean equivalent tangential force at the nominal tool radius.

    Work per revolution is specific energy times fresh volume removed. Divide
    by the nominal peripheral distance per revolution. This model applies to
    any supported envelope and motion, and contains no tooth-phase mechanics.
    """
    specific_energy_n_mm2: float = 1000.0
    name = "specific-energy"
    metric = "mean equivalent tangential force"
    requires_detail = False

    def __post_init__(self):
        _positive(self.specific_energy_n_mm2, "specific energy")

    def _force(self, area, segment, tool):
        distance = math.tau * _positive(tool.get("radius"), "reference radius")
        return self.specific_energy_n_mm2 * area * _feed_per_rev(segment) / distance

    def evaluate(self, reading, segment, tool):
        area = _area(reading)
        return self._force(area, segment, tool) if area else 0.0

    def row_bound(self, segment, tool, advance, depth):
        _flat_row(tool, advance, depth)
        return self._force(advance * depth, segment, tool)


@dataclass(frozen=True)
class SectorFluxPeak:
    """Synthetic 3D frozen-pose peak for equally spaced straight cutting edges.

    Treat each angular bin's removed area per radian q as constant. Assign a
    chip section (feed per tooth)*q/reference radius to a tooth in that bin.
    Apply local tangential, radial and axial coefficients. This effective-radius
    law ignores how nose radius, edge inclination and chip thickness vary along
    the tooth. It can exercise 3D force-sensitive planning without calibration.
    """
    tangential_n_mm2: float = 1000.0
    radial_n_mm2: float = 300.0
    axial_n_mm2: float = 200.0
    flutes: int = 2
    name = "sector-flux"
    metric = "peak resultant force"
    requires_detail = True

    def __post_init__(self):
        _positive(self.tangential_n_mm2, "tangential coefficient")
        _nonnegative(self.radial_n_mm2, "radial coefficient")
        _nonnegative(self.axial_n_mm2, "axial coefficient")
        if type(self.flutes) is not int or not 1 <= self.flutes <= 256:
            raise ValueError("expected an integral tooth count in 1..256")

    def evaluate(self, reading, segment, tool):
        area = _area(reading)
        if area == 0:
            return 0.0
        intervals = _sectors(reading, area)
        radius = _positive(tool.get("radius"), "reference radius")
        scale = _feed_per_rev(segment) / (self.flutes * radius)
        pitch = 360 / self.flutes
        starts = [lo for lo, *_ in intervals]
        # Between adjacent boundaries modulo tooth pitch every flute's q is
        # constant. The entire XY resultant then rotates rigidly and its norm
        # is constant. One interior phase per interval finds this bin model's peak.
        events = sorted({0.0, pitch, *(end % pitch for lo, hi, _, _ in intervals for end in (lo, hi))})
        teeth = [(math.cos(math.radians(j * pitch)), math.sin(math.radians(j * pitch))) for j in range(self.flutes)]
        peak = 0.0
        for left, right in zip(events, events[1:]):
            if right - left < 1e-10:
                continue
            phase = (left + right) / 2
            rr = ri = total = 0.0
            for tooth, (cx, cy) in enumerate(teeth):
                angle = (phase + tooth * pitch + 180) % 360 - 180
                i = bisect_right(starts, angle) - 1
                if i >= 0 and angle < intervals[i][1]:
                    q = intervals[i][3]
                    rr += q * cx
                    ri += q * cy
                    total += q
            # Radial and tangential resultants form perpendicular copies of
            # the same sum of rotating tooth vectors. Axial contributions add.
            xy = math.hypot(self.tangential_n_mm2, self.radial_n_mm2) * math.hypot(rr, ri)
            peak = max(peak, scale * math.hypot(xy, self.axial_n_mm2 * total))
        return peak

    def row_bound(self, segment, tool, advance, depth):
        cosine = _flat_row(tool, advance, depth)
        # On a flat row only the open leading half cuts. Bound the vector
        # resultant by the sum of the largest simultaneous tooth magnitudes.
        teeth = (self.flutes + 1) // 2
        magnitude = math.hypot(self.tangential_n_mm2, self.radial_n_mm2, self.axial_n_mm2)
        return magnitude * _feed_per_rev(segment) / self.flutes * depth * cosine * teeth

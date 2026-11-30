"""Check the fit and helical quadrature independently of measured peak error."""
import json
import math
import os
from pathlib import Path

import pytest

from force_limited_raster import native_bin_dir
from measured_side_force import HELIX, RADIUS, TEETH, fit, predict


def integrated_peak(record, shear, edge):
    """Integrate in z analytically where a cylindrical helical flute intersects the wall.

    At each azimuth θ the chip is fz·cos(θ), local cutting force densities are
    Kc·chip + Ke/cos(helix), and dθ/dz is constant along a flute. Integrating
    just the interval inside the stock removes the production axial quadrature.
    """
    ap, ae = record['ap'], record['ae']
    fz = record['feed'] / (TEETH * record['rpm'])
    k = math.tan(HELIX) / RADIUS
    kt, kr, ka = [c * fz for c in shear]
    et, er, ea = [e / math.cos(HELIX) for e in edge]
    entry = -math.pi / 2
    exit_ = math.asin(ae / RADIUS - 1)
    peak = 0.0
    # Equal teeth repeat every quarter turn. Align the candidate phases to the
    # kinks as flute endpoints enter/exit the wall, as well as a dense phase grid.
    pitch = math.tau / TEETH
    phases = [pitch * i / 2048 for i in range(2048)]
    phases.extend((-theta + shift) % pitch for theta in [entry, exit_] for shift in [0, ap*k])
    for phase in phases:
        fx = fy = fa = 0.0
        for tooth in range(TEETH):
            bottom = (tooth * pitch - phase + math.pi) % math.tau - math.pi
            # ap*k < pi/2 on every case; a wrap through ±pi cannot re-enter the wall.
            lo, hi = max(entry, bottom), min(exit_, bottom + ap * k)
            if lo >= hi:
                continue
            cosine = math.sin(hi) - math.sin(lo)
            sine = math.cos(lo) - math.cos(hi)
            cosine2 = (hi - lo) / 2 + (math.sin(2 * hi) - math.sin(2 * lo)) / 4
            sine_cosine = (math.sin(hi)**2 - math.sin(lo)**2) / 2
            fx -= kr * cosine2 + er * cosine + kt * sine_cosine + et * sine
            fy += kt * cosine2 + et * cosine - kr * sine_cosine - er * sine
            fa += ka * cosine + ea * (hi - lo)
        peak = max(peak, math.hypot(fx, fy, fa) / k)
    return peak


def test_measured_calibration_and_held_out_quadrature():
    data = json.loads(Path(__file__).with_name('measured_side_force.json').read_text())
    records = data['records']
    assert set(data['calibration']).isdisjoint(data['held_out'])
    shear, edge = fit([records[name] for name in data['calibration']])
    assert shear == pytest.approx([959.85409, 448.43102, -352.94711], abs=1e-5)
    assert edge == pytest.approx([14.12354, 13.08675, 4.04695], abs=1e-5)
    binary = Path(os.environ.get('CHIPWISE_ENGAGEMENT_BIN', native_bin_dir() / 'chipwise-engagement'))
    for name in data['held_out']:
        row = records[name]
        result = predict(binary, row, shear, edge, slices=80, phases=5760)
        # This tolerance is for a discrete edge/phase quadrature against the
        # exact-in-height geometric model. Experimental residuals are a separate
        # output in measured_side_force.py and can greatly exceed this difference.
        assert result['peakNormN'] == pytest.approx(integrated_peak(row, shear, edge), abs=0.75), name

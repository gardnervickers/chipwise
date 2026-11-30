"""Adversarial engagement and force checks against independently constructed solids."""
import json
import math
import os
from pathlib import Path
import subprocess

import pytest

from engagement_force import SectorFluxPeak, SpecificEnergy, StraightFluteShear
from force_limited_raster import native_bin_dir


FLAT = {"shape": "flat", "radius": 3.0, "fluteLength": 6.0}
RINGS = {"shape": "bands", "radius": 4.0, "fluteLength": 5.0, "bands": [
    {"bottom": 0, "top": 1, "radius": 3},
    {"bottom": 1, "top": 2.5, "radius": 1.5},
    {"bottom": 3.5, "top": 5, "radius": 4},
]}
CUT = {"feed_mm_min": 600, "spindle_rpm": 5000, "spindle_direction": "cw"}


def box(lo, hi):
    return {"min": dict(zip("xyz", lo)), "max": dict(zip("xyz", hi))}


BILLET = [box((-30, -30, -10), (30, 30, 0))]


def chord(a, b, tool=FLAT, direction=1, kind="cut"):
    return {"from": a, "to": b, "tool": tool, "dir": direction, "kind": kind}


def query(stock, moves, requests, angular_step=0.5, profile_bands=64, detail=True, force_model=None, phases=216):
    binary = Path(os.environ.get("CHIPWISE_ENGAGEMENT_BIN", native_bin_dir() / "chipwise-engagement"))
    packet = {"stock": stock, "moves": moves, "settings": {
        "angularStepDeg": angular_step, "profileBands": profile_bands},
        "samples": [{"index": i, "fraction": f, "detail": detail} for i, f in requests]}
    if force_model is not None:
        packet["forceModels"] = {"test": force_model}
        for sample in packet["samples"]:
            sample["force"] = {"model": "test", "feedMmMin": 600, "rpm": 5000, "phases": phases}
    response = subprocess.run([binary], input=json.dumps(packet) + "\n", text=True,
                              capture_output=True, check=True)
    result = json.loads(response.stdout)
    assert "error" not in result, result
    return result["results"]


def bands(tool):
    if tool["shape"] == "flat":
        return [(0.0, tool["fluteLength"], tool["radius"])]
    assert tool["shape"] == "bands"
    return [(b["bottom"], b["top"], b["radius"]) for b in tool["bands"]]


def active_slabs(move):
    assert move["from"][2] == move["to"][2]
    z0, sign = move["from"][2], move["dir"]
    return [(min(z0 + sign*a, z0 + sign*b), max(z0 + sign*a, z0 + sign*b), r)
            for a, b, r in bands(move["tool"])]


def capsule(move, radius):
    ax, ay, _ = move["from"]
    bx, by, _ = move["to"]
    dx, dy = bx-ax, by-ay
    length2 = dx*dx + dy*dy
    def contains(x, y):
        t = max(0., min(1., ((x-ax)*dx + (y-ay)*dy)/length2)) if length2 else 0.
        return (x-ax-t*dx)**2 + (y-ay-t*dy)**2 <= radius*radius + 1e-12
    return contains


def planar_reference(stock, moves, index, fraction, sectors=900):
    """Slice this prismatic fixture at every exact Z transition. In each slice
    fresh stock is the union of known rectangles minus capsules of earlier cuts.
    Integrate over the forward semicircle of each cylindrical band in XY.
    """
    move = moves[index]
    ax, ay, az = move["from"]
    bx, by, bz = move["to"]
    assert az == bz
    x, y = ax + fraction*(bx-ax), ay + fraction*(by-ay)
    heading = math.atan2(by-ay, bx-ax)
    current = active_slabs(move)
    slabs = []
    limits = {b[side]["z"] for b in stock for side in ("min", "max")}
    for bottom, top, _ in current:
        limits.update((bottom, top))
    for previous in moves[:index]:
        if previous["kind"] == "rapid" or previous["from"] == previous["to"]:
            continue
        for bottom, top, r in active_slabs(previous):
            slabs.append((bottom, top, capsule(previous, r)))
            limits.update((bottom, top))
    levels = sorted(limits)
    layers = []
    for lo, hi in zip(levels, levels[1:]):
        z = 0.5*(lo+hi)
        radii = [r for a, b, r in current if a < z < b]
        boxes = [b for b in stock if b["min"]["z"] < z < b["max"]["z"]]
        if radii and boxes:
            voids = [hole for a, b, hole in slabs if a < z < b]
            layers.append((hi-lo, max(radii), boxes, voids))

    dtheta = math.pi/sectors
    angle = axial = swept = peak = 0.
    for i in range(sectors):
        theta = -math.pi/2 + (i+0.5)*dtheta
        ux, uy = math.cos(theta+heading), math.sin(theta+heading)
        depth = 0.
        for thickness, radius, boxes, voids in layers:
            px, py = x+radius*ux, y+radius*uy
            inside = any(b["min"]["x"] <= px <= b["max"]["x"] and
                         b["min"]["y"] <= py <= b["max"]["y"] for b in boxes)
            if inside and not any(hole(px, py) for hole in voids):
                depth += thickness
                swept += radius*thickness*math.cos(theta)*dtheta
        if depth:
            angle += math.degrees(dtheta)
            axial = max(axial, depth)
            peak = max(peak, depth*math.cos(theta))
    return angle, axial, swept, peak*0.06*math.hypot(1000, 300)


def check_planar(stock, moves, requests):
    for (i, f), e in zip(requests, query(stock, moves, requests), strict=True):
        angle, depth, swept, force = planar_reference(stock, moves, i, f)
        assert e["status"] == "ok", (i, f, e)
        tool = moves[i]["tool"]
        assert e["angleDeg"] == pytest.approx(angle, abs=1.3), (i, f)
        assert e["axialDepthMm"] == pytest.approx(depth, abs=1e-7), (i, f)
        assert e["endContactFraction"] == 0
        assert e["sweptAreaMm2"] == pytest.approx(swept, abs=0.08), (i, f)
        energy = SpecificEnergy(specific_energy_n_mm2=1000).evaluate(e, CUT, tool)
        assert energy == pytest.approx(1000*swept*600/(math.tau*tool["radius"]*5000), abs=0.6)
        if tool["shape"] == "flat":
            shear = StraightFluteShear(tangential_n_mm2=1000, radial_n_mm2=300).evaluate(e, CUT, tool)
            assert shear == pytest.approx(force, abs=1.35), (i, f, force)
        yield e


def test_peak_chip_thickness_and_peak_depth_occur_on_different_lobes():
    # A 5 mm high wall intercepts only glancing tooth phases; the shallow
    # central rib sees peak chip thickness. Multiplying independent maxima
    # would overstate peak force by more than a factor of two.
    stock = [box((-15, 2.75, -5), (15, 6, 0)), box((-15, -0.45, -1), (15, 0.45, 0)),
             box((-15, -5, -3.2), (15, -2.8, -2))]
    moves = [chord((-11, 0, -5), (11, 0, -5))]
    e, = check_planar(stock, moves, [(0, 0.5)])
    assert len(e["contactArcsDeg"]) == 3
    actual = StraightFluteShear().evaluate(e, CUT, FLAT)
    assert actual < 0.45*(5*0.06*math.hypot(1000, 300))


def test_crossed_reentry_and_flipped_history_leave_different_depths_at_each_phase():
    moves = [chord((-11, -3, -4), (11, 3, -4)),
             chord((6, -8, -8), (6, 8, -8), {**FLAT, "radius": 2, "fluteLength": 2}, -1),
             chord((7, -8, -9), (7, 9, -9), {**FLAT, "radius": 4, "fluteLength": 3}),
             chord((-14, 0.8, -9), (14, 0.8, -9))]
    check = list(check_planar(BILLET, moves, [(3, f) for f in (0.2, 0.41, 0.56, 0.65, 0.76, 0.9)]))
    assert len({round(e["sweptAreaMm2"], 1) for e in check}) >= 4


def test_band_neck_and_interrupted_rings_survive_mixed_tool_crossing_and_reverse():
    small = {**FLAT, "fluteLength": 0.7, "radius": 3.5}
    previous = chord((-10, -2, -6), (11, 1, -6), RINGS)
    middle = chord((-2, -10, -3.1), (-2, 10, -3.1), small)
    cut = chord((-12, 1, -6), (12, 1, -6), RINGS)
    reverse = chord(cut["to"], cut["from"], RINGS)
    moves = [previous, middle, cut, reverse]
    trace = list(check_planar(BILLET, moves, [(2, f) for f in (0.28, 0.49, 0.7)] + [(3, 0.48)]))
    assert trace[-1]["sweptAreaMm2"] == 0
    assert min(e["sweptAreaMm2"] for e in trace[:-1]) > 0


@pytest.mark.parametrize("rotation", [0, 0.713])
def test_drifting_reentry_loop_over_an_earlier_partial_depth_pass(rotation):
    n, orbit, drift = 24, 6., 1.5/math.tau
    def point(i, z, lead=0.):
        t = math.tau*i/n
        x, y = drift*t+orbit*math.cos(t), lead+orbit*math.sin(t)
        return (x*math.cos(rotation)-y*math.sin(rotation),
                x*math.sin(rotation)+y*math.cos(rotation), z)
    moves = [chord(point(i, -2.5), point(i+1, -2.5)) for i in range(n)]
    moves.extend(chord(point(i, -4, 0.8), point(i+1, -4, 0.8)) for i in range(n, 2*n))
    trace = list(check_planar(BILLET, moves, [(n+i, 0.5) for i in [0, 5, 12, 18, 23]]))
    assert len({round(e["sweptAreaMm2"]) for e in trace}) > 2


def test_resolution_exposes_a_thin_grazing_sector_missed_by_coarse_phase_samples():
    # A 0.2° milling rib fits entirely between the two 2°-grid rays nearest feed.
    low, high = 0.02, 0.22
    y0, y1 = (3*math.sin(math.radians(a)) for a in (low, high))
    stock = [box((-6, y0, -2), (6, y1, 0))]
    moves = [chord((-5, 0, -2), (5, 0, -2))]
    coarse, = query(stock, moves, [(0, 0.5)], angular_step=2)
    fine, = query(stock, moves, [(0, 0.5)], angular_step=0.1)
    assert coarse["angleDeg"] == 0
    assert fine["angleDeg"] == pytest.approx(high-low, abs=0.02)
    assert fine["sweptAreaMm2"] == pytest.approx(2*(y1-y0), abs=0.00008)
    assert StraightFluteShear().evaluate(fine, CUT, FLAT) == pytest.approx(
        2*0.06*math.hypot(1000, 300)*math.cos(math.radians(low)), abs=0.01)


def test_integrating_ring_flux_over_a_whole_traverse_recovers_signed_stock_volume():
    stock = [box((-6, -2.6, -6), (6, 2.6, 0))]
    pilot = {**FLAT, "radius": 1, "fluteLength": 2}
    moves = [chord((0, -9, -5), (0, 9, -5), pilot),
             chord((-14, 0, -6), (14, 0, -6), RINGS)]
    # Clip each annular band's horizontal traverse to the blank width. The
    # crossing pilot removed a 2×3×1.5 mm portion of the middle disk's path.
    required = 12*(5.2*1 + 3*1.5 + 5.2*1.5) - 2*3*1.5
    n = 224
    trace = query(stock, moves, [(1, (i+0.5)/n) for i in range(n)], angular_step=0.5, detail=False)
    assert all(e["status"] == "ok" for e in trace)
    assert sum(e["sweptAreaMm2"] for e in trace)*28/n == pytest.approx(required, abs=0.35)


def test_four_tooth_full_slot_combines_simultaneous_orthogonal_tooth_vectors():
    tool, depth = FLAT, 2
    e, = query(BILLET, [chord((-9, 1, -depth), (9, 1, -depth))], [(0, 0.5)])
    # Two orthogonal teeth advance simultaneously. Their chip sections scale
    # as cos(phi) and sin(phi), so their XY vector sum has constant magnitude.
    # At phi=45°, their summed axial component reaches sqrt(2) times one peak.
    force = SectorFluxPeak(flutes=4).evaluate(e, CUT, tool)
    expected = (600/(5000*4))*depth*math.sqrt(1000**2 + 300**2 + 2*200**2)
    assert force == pytest.approx(expected, abs=0.08)


def reference_phase_peak(flutes, radius, flux, phase_count=900):
    """Directly sum forces in global XY at evenly spaced spindle phases."""
    peak = 0.
    for i in range(phase_count):
        fx = fy = fz = 0.
        for j in range(flutes):
            theta = math.tau*(j+i/phase_count)/flutes
            chip = (600/(5000*flutes))*flux(theta)/radius
            c, s = math.cos(theta), math.sin(theta)
            fx += chip*(300*c - 1000*s)
            fy += chip*(300*s + 1000*c)
            fz += chip*200
        peak = max(peak, math.sqrt(fx*fx+fy*fy+fz*fz))
    return peak


def double_disk():
    return {"shape": "bands", "radius": 3, "fluteLength": 2.5, "bands": [
        {"bottom": 0, "top": 0.5, "radius": 3},
        {"bottom": 2, "top": 2.5, "radius": 3},
    ]}


@pytest.mark.parametrize("direction", [1, -1])
def test_axial_shadow_changes_force_while_projected_contact_remains_one(direction):
    tool = double_disk()
    stock = [box((-12, -12, -20), (12, 12, 20))]
    plunge = chord((0, 0, 0), (0, 0, -5*direction), tool, direction)
    readings = query(stock, [plunge], [(0, 0.1), (0, 0.8)])
    for faces, e in zip([2, 1], readings, strict=True):
        # Once travel exceeds the 1.5 mm gap the leading disk has swept the
        # complete second face. Before then two distinct stock layers are cut.
        area = faces*math.pi*3**2
        assert e["motion"] == "plunge" and e["angleDeg"] == 0
        assert e["endContactFraction"] == pytest.approx(1)
        assert e["sweptAreaMm2"] == pytest.approx(area, abs=1e-7)
        # Opposed flutes cancel their radial and tangential force; axial adds.
        assert SectorFluxPeak().evaluate(e, CUT, tool) == pytest.approx(200*600/5000*faces*3/2)


@pytest.mark.parametrize("direction", [1, -1])
def test_diagonal_band_shadow_is_the_lens_of_two_offset_disks(direction):
    tool = double_disk()
    r, slope, gap = 3, 0.75, 1.5
    run = math.hypot(10, 10)
    stock = [box((-20, -20, -30), (20, 20, 30))]
    move = chord((-5, -5, -2*direction), (5, 5, (-2-slope*run)*direction), tool, direction)
    e, = query(stock, [move], [(0, 0.65)], angular_step=0.5, profile_bands=128)
    # At the height of the second advancing face, the nearest prior center
    # of the leading disk is s behind the current tip. Within the current
    # footprint its shadow is precisely the intersection of the two disks.
    s = gap/slope
    lens = 2*r*r*math.acos(s/(2*r)) - s*math.sqrt(4*r*r-s*s)/2
    vxy = 1/math.hypot(1, slope)
    down = slope*vxy
    area = 2*r*vxy + down*(2*math.pi*r*r-lens)
    assert e["angleDeg"] == pytest.approx(180)
    assert e["axialDepthMm"] == pytest.approx(1)
    assert e["endContactFraction"] == pytest.approx(1)
    assert e["sweptAreaMm2"] == pytest.approx(area, abs=0.035)

    def q(theta):
        c = math.cos(theta)
        # s<R, so the ray starts inside the shadow and exits at its positive root.
        shadow_radius = min(r, -s*c + math.sqrt(r*r-s*s*(1-c*c)))
        return max(0., r*vxy*c) + down*(r*r - 0.5*shadow_radius**2)
    for teeth in [2, 3]:
        force = SectorFluxPeak(flutes=teeth).evaluate(e, CUT, tool)
        assert force == pytest.approx(reference_phase_peak(teeth, r, q), abs=0.5)


def swept_disk_contains(move, bottom, top, radius):
    """Invert Z first, then measure XY distance to that restricted centerline."""
    start, end = move["from"], move["to"]
    dx, dy, dz = (b-a for a, b in zip(start, end))
    length2 = dx*dx+dy*dy
    za, zb = sorted((move["dir"]*bottom, move["dir"]*top))
    low, high = min(start[2], end[2])+za, max(start[2], end[2])+zb
    xmin, xmax = min(start[0], end[0])-radius, max(start[0], end[0])+radius
    ymin, ymax = min(start[1], end[1])-radius, max(start[1], end[1])+radius

    def contains(x, y, z):
        if not (low <= z <= high and xmin <= x <= xmax and ymin <= y <= ymax):
            return False
        if dz:
            a, b = sorted(((z-zb-start[2])/dz, (z-za-start[2])/dz))
            enter, leave = max(0., a), min(1., b)
            if enter > leave:
                return False
        else:
            enter, leave = 0., 1.
        px, py = x-start[0], y-start[1]
        t = min(leave, max(enter, (px*dx+py*dy)/length2)) if length2 else enter
        return (px-dx*t)**2+(py-dy*t)**2 <= radius*radius
    return contains


def sphere_reference(stock, previous, move, fraction, azimuths, slices):
    """Integrate velocity dot normal over the active spherical surface.
    This fixture uses a ball with flutes ending at its equator. Previous
    mixed-tool sweeps are tested by inverting Z, independently of the engine.
    """
    r = move["tool"]["radius"]
    assert r == move["tool"]["fluteLength"] and move["tool"]["shape"] == "ball"
    x, y, z = (a+fraction*(b-a) for a, b in zip(move["from"], move["to"]))
    dx, dy, dz = (b-a for a, b in zip(move["from"], move["to"]))
    sign = move["dir"]
    speed = math.sqrt(dx*dx+dy*dy+dz*dz)
    vxy, vz = math.hypot(dx, dy)/speed, sign*dz/speed
    heading = math.atan2(dy, dx)
    cleared = [swept_disk_contains(m, *band) for m in previous
               if m["kind"] != "rapid" for band in bands(m["tool"])]
    # The sphere's surface area per unit height and azimuth is exactly R.
    dh = r/slices
    rings = []
    for j in range(slices):
        h = (j+0.5)*dh
        rho = math.sqrt(2*r*h-h*h)
        rings.append((z+sign*h, rho, rho/r, (r-h)/r))
    dphi = math.tau/azimuths
    arc = depth = face = 0.
    flux = []
    for i in range(azimuths):
        theta = (i+0.5)*dphi
        ux, uy = math.cos(theta+heading), math.sin(theta+heading)
        vr = vxy*math.cos(theta)
        q = height = 0.
        for pz, rho, normal_r, normal_down in rings:
            outward = vr*normal_r-vz*normal_down
            if outward <= 0:
                continue
            px, py = x+rho*ux, y+rho*uy
            if not any(b["min"]["x"] <= px <= b["max"]["x"] and
                       b["min"]["y"] <= py <= b["max"]["y"] and
                       b["min"]["z"] <= pz <= b["max"]["z"] for b in stock):
                continue
            if any(hole(px, py, pz) for hole in cleared):
                continue
            q += outward*r*dh
            height += dh
            face += normal_down*r*dh*dphi
        if height:
            arc += math.degrees(dphi)
        depth = max(depth, height)
        flux.append(q)
    area = sum(flux)*dphi

    def angular_flux(theta):
        return flux[int(theta % math.tau / dphi) % azimuths]
    return (arc, depth, face/(math.pi*r*r), area,
            reference_phase_peak(3, r, angular_flux, phase_count=azimuths))


def test_helical_stock_history_and_opposite_setup_on_a_three_axis_ball_ramp():
    # A clipped twelve-chord helix clears an inclined groove from above.
    # A back-side diagonal ramp crosses it; the ball then traverses this web.
    stock = [box((-12,-12,-6), (12,12,0))]
    small = {**FLAT, "radius": 1.4, "fluteLength": 3}
    def point(i):
        t = math.tau*i/12
        return (3.5*math.cos(t), 3.5*math.sin(t), -1.1 - 1.2*i/12)
    history = [chord(point(i), point(i+1), small) for i in range(12)]
    history.append(chord((-7,-1,-4.4), (7,1,-1.7), {**FLAT, "radius": 2.5}, -1))
    ball = {"shape":"ball","radius":2.,"fluteLength":2.}
    finish = chord((-4, -4, -3), (5, 5, -0.6), ball)
    requests = [(len(history), f) for f in (0.19, 0.5, 0.74)]
    for (_, f), e in zip(requests, query(stock, [*history, finish], requests, 0.5, 96), strict=True):
        expected = sphere_reference(stock, history, finish, f, 720, 160)
        arc, depth, face, area, peak = expected
        assert e["angleDeg"] == pytest.approx(arc, abs=4)
        assert e["axialDepthMm"] == pytest.approx(depth, abs=0.045)
        assert e["endContactFraction"] == pytest.approx(face, abs=0.007)
        assert e["sweptAreaMm2"] == pytest.approx(area, abs=0.05)
        assert SpecificEnergy().evaluate(e, CUT, ball) == pytest.approx(
            1000*area*600/(math.tau*ball["radius"]*5000), abs=0.5)
        assert SectorFluxPeak(flutes=3).evaluate(e, CUT, ball) == pytest.approx(peak, abs=1.7)


@pytest.mark.parametrize("tool", [FLAT, RINGS], ids=["flat", "bands"])
@pytest.mark.parametrize("dz", [0, -1], ids=["lateral", "ramp"])
def test_last_pose_uses_material_approached_before_the_endpoint(tool, dz):
    # No cut, including its last pose, may report entering material beyond
    # the commanded endpoint. A fresh cut must still engage at the same pose.
    cut = chord((-8, 0, -4), (8, 0, -4+dz), tool)
    virgin, end, *recuts = query(
        BILLET, [cut, cut], [(0, 1-1e-7), (0, 1), (1, 0.35), (1, 1-1e-7), (1, 1)])
    assert virgin["sweptAreaMm2"] > 0
    assert end["sweptAreaMm2"] == pytest.approx(virgin["sweptAreaMm2"], abs=3e-5)
    for sample in recuts:
        assert sample["angleDeg"] == 0
        assert sample["axialDepthMm"] == 0
        assert sample["sweptAreaMm2"] == 0
        assert sample["endContactFraction"] == 0
        assert SectorFluxPeak().evaluate(sample, CUT, tool) == 0


def edge_model(tool, stations, rotation="clockwise"):
    return {"tool": tool, "rotation": rotation, "coefficients": {
        "shearNPerMm2": [900, 200, 50], "edgeNPerMm": [3, 4, 1]},
        "teeth": [{"phaseOffsetRad": pitch, "stations": stations} for pitch in (0, math.pi)]}


def station(radius, height, normal, width, length, twist=0):
    return {"radiusMm": radius, "heightMm": height, "normal": normal,
            "widthMm": width, "edgeLengthMm": length, "phaseOffsetRad": twist}


@pytest.mark.parametrize("direction", [1, -1])
def test_physical_face_stations_lose_torque_and_thrust_when_a_second_face_is_shadowed(direction):
    tool = double_disk()
    lower = station(1, 0, [0, -1], 0.6, 0.8)
    upper = station(2.7, 2, [0, -1], 1, 1.2, 0.33)
    model = edge_model(tool, [lower, upper])
    plunge = chord((0, 0, 0), (0, 0, -5*direction), tool, direction)
    stock = [box((-12,-12,-20), (12,12,20))]
    reads = query(stock, [plunge, plunge],
                  [(0, 0.1), (0, 0.8), (0, 1), (1, 1)], force_model=model)
    for e, active in zip(reads, [[lower, upper], [lower], [lower], []], strict=True):
        # Each active pair cancels in XY. Force along the spindle and torque
        # add. Different physical radii weight their tangential loads differently.
        thrust = 2*sum(200*0.06*s["widthMm"] + 4*s["edgeLengthMm"] for s in active)
        torque = 0.002*sum(s["radiusMm"]*(900*0.06*s["widthMm"]+3*s["edgeLengthMm"]) for s in active)
        loads = e["force"]
        assert loads["peakNormN"] == pytest.approx(thrust, abs=1e-8)
        assert loads["mean"]["forceWorldN"] == pytest.approx([0, 0, direction*thrust], abs=1e-8)
        assert loads["mean"]["torqueNm"] == pytest.approx(torque, abs=1e-10)


@pytest.mark.parametrize("rotation", ["clockwise", "counterclockwise"])
def test_physical_spherical_edge_station_on_a_three_axis_ramp_has_a_closed_form_peak(rotation):
    # Ring on a sphere with meridian normal (0.8, -0.6), i.e. a 3-4-5 triangle.
    # With ascending local slope 0.5 the back half of the sphere never advances.
    r = 2.5
    tool = {"shape": "ball", "radius": r, "fluteLength": 3}
    width, length = 0.7, 0.9
    edge = station(0.8*r, 0.4*r, [0.8, -0.6], width, length)
    model = edge_model(tool, [edge], rotation)
    m = chord((-2,0,-4), (2,0,-2), tool)
    e, = query(BILLET, [m], [(0, 0.5)], force_model=model, phases=360)
    # Peak occurs with one leading flute at world +X; the opposite flute is clear.
    projection = (0.8 - 0.6*0.5)/math.hypot(1, 0.5)
    area = 0.06*width*projection
    tangential, normal, meridian = (900*area+3*length, 200*area+4*length, 50*area+length)
    radius_force = -0.8*normal+0.6*meridian
    z_force = 0.6*normal+0.8*meridian
    spin = -1 if rotation == "clockwise" else 1
    force = e["force"]
    assert force["peakNormN"] == pytest.approx(math.hypot(tangential, normal, meridian), abs=1e-8)
    assert force["peak"]["forceWorldN"] == pytest.approx(
        [radius_force, -spin*tangential, z_force], abs=1e-8)
    assert force["peak"]["torqueNm"] == pytest.approx(-spin*edge["radiusMm"]*tangential/1000)


@pytest.mark.parametrize("tool", [RINGS, {"shape": "ball", "radius": 2, "fluteLength": 4}],
                         ids=["rings", "ball"])
def test_entire_reversed_xyz_helix_stays_inside_its_earlier_swept_solid(tool):
    n = 24
    def at(i):
        t = math.tau*i/n + 0.213
        return (6*math.cos(t), 6*math.sin(t), -3-1.73*i/n)
    forward = [chord(at(i), at(i+1), tool) for i in range(n)]
    reverse = [chord(m["to"], m["from"], tool) for m in reversed(forward)]
    requests = [(n+i, f) for i in [0, 4, 13, 23] for f in [0, 0.37, 1]]
    for e in query(BILLET, forward+reverse, requests):
        assert e["angleDeg"] == 0
        assert e["endContactFraction"] == 0
        assert e["sweptAreaMm2"] == 0


def test_variable_pitch_physical_edges_cross_a_wall_with_depth_dependent_immersion():
    # At z=-0.5 the earlier shallow pass cut up to world y=1. At z=-2,
    # all of the advancing circumference remains. The upper station lags
    # the lower station on each tooth. Unequal pitch makes the passages 3:1.
    first = chord((-10,-2,-1), (10,-2,-1))
    cut = chord((-10,0.28,-3), (10,0.28,-3))
    stations = [station(3, 1, [1,0], 1.1, 1.2, 0.11), station(3, 2.5, [1,0], 0.7, 0.8, 0.78)]
    teeth = [(0., 0.75), (math.pi/2, 0.25)]
    model = edge_model(FLAT, stations)
    model["teeth"] = [{"phaseOffsetRad": phi, "stations": [dict(s, passageFraction=passage) for s in stations]}
                      for phi, passage in teeth]
    phases = 360
    e, = query(BILLET, [first, cut], [(1, 0.5)], force_model=model, phases=phases)
    # Sum the individual vectors and lever arms at every requested spindle phase.
    # Prior-stock membership here is a simple analytic wall at the upper station.
    values = []
    for i in range(phases):
        fx = fy = fz = torque = 0.
        for pitch, passage in teeth:
            for s in stations:
                theta = -math.tau*i/phases + pitch + s["phaseOffsetRad"]
                c, sn = math.cos(theta), math.sin(theta)
                if c <= 0 or (s["heightMm"] > 2 and 0.28 + 3*sn <= 1):
                    continue
                chip = 600/5000*passage*c*s["widthMm"]
                ft = 900*chip + 3*s["edgeLengthMm"]
                fn = 200*chip + 4*s["edgeLengthMm"]
                fm = 50*chip + s["edgeLengthMm"]
                fx += -fn*c-ft*sn
                fy += -fn*sn+ft*c
                fz += fm
                torque += 3*ft/1000
        values.append((fx, fy, fz, torque))
    force = e["force"]
    peak = max(values, key=lambda v: math.hypot(*v[:3]))
    assert force["peak"]["forceWorldN"] == pytest.approx(peak[:3], abs=1e-8)
    assert force["peak"]["torqueNm"] == pytest.approx(peak[3], abs=1e-10)
    mean = [sum(row[i] for row in values)/phases for i in range(4)]
    assert force["mean"]["forceWorldN"] == pytest.approx(mean[:3], abs=1e-8)
    assert force["mean"]["torqueNm"] == pytest.approx(mean[3], abs=1e-10)


@pytest.mark.parametrize("tool", [RINGS, {"shape": "ball", "radius": 2, "fluteLength": 4}],
                         ids=["rings", "ball"])
def test_resegmented_reverse_is_air_but_a_real_three_micron_increment_removes_stock(tool):
    # Precisely the same polygonal XYZ locus in both directions, but none
    # of its corresponding moves share both endpoints. Also sample a join
    # in each direction; exact tuple identity cannot establish these results.
    end = [(5*math.cos(0.39+math.tau*i/16), 5*math.sin(0.39+math.tau*i/16),
            -3.2-1.4*i/16) for i in range(17)]
    def lerp(a, b, f):
        return tuple(x+f*(y-x) for x,y in zip(a,b))
    forward = []
    for a,b in zip(end, end[1:]):
        c = lerp(a, b, 0.32)
        forward.extend([chord(a,c,tool), chord(c,b,tool)])
    reverse = []
    for a,b in reversed(list(zip(end, end[1:]))):
        c = lerp(b, a, 0.47)
        reverse.extend([chord(b,c,tool), chord(c,a,tool)])
    last_a, last_b = end[-2:]
    def lower(p):
        return (p[0],p[1],p[2]-0.003)
    deeper = chord(lower(last_a), lower(last_b), tool)
    moves = [*forward, *reverse, deeper]
    probes = [(len(forward)+i, f) for i,f in [(0,1), (1,(0.68 - 0.47) / 0.53),
                                                (10,0.43), (17,1), (31,1)]]
    *air, fresh = query(BILLET, moves, [*probes, (len(moves)-1,0.58)])
    for e in air:
        assert e["angleDeg"] == 0 and e["endContactFraction"] == 0 and e["sweptAreaMm2"] == 0
    assert fresh["sweptAreaMm2"] > 1e-6
    assert SpecificEnergy().evaluate(fresh, CUT, tool) > 0
    assert SectorFluxPeak().evaluate(fresh, CUT, tool) > 0

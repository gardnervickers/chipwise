"""Write a STEP counterpart to chipwise-camcheck's turbine-blade mesh."""

from argparse import ArgumentParser
from math import cos, hypot, pi, radians, sin, sqrt, tau
from pathlib import Path

from build123d import Align, Box, Edge, Pos, Solid, Wire, export_step


SECTION_STEPS = 120
SPAN_STEPS = 24
SPAN_MM = 70.0
ROOT_CHORD_MM = 34.0
TIP_CHORD_MM = 26.0
TIP_TWIST_DEG = 35.0
THICKNESS_RATIO = 0.18
THICKNESS_BIAS = 0.28
CAMBER_RATIO = 0.018
PLATFORM_DEPTH_MM = 4.0
ROOT_DEPTH_MM = 9.0


def section(z, root_blend):
    """Sample the same twisted/tapered skin and offset blend as the Rust mesh."""
    fraction = z / SPAN_MM
    chord = ROOT_CHORD_MM + (TIP_CHORD_MM - ROOT_CHORD_MM) * fraction
    twist = radians(TIP_TWIST_DEG) * fraction
    sin_twist, cos_twist = sin(twist), cos(twist)
    offset = (
        root_blend - sqrt(max(0.0, root_blend**2 - (z - root_blend) ** 2))
        if z < root_blend else 0.0
    )

    points = []
    for index in range(SECTION_STEPS):
        theta = tau * index / SECTION_STEPS
        s, c = sin(theta), cos(theta)
        x = 0.5 * c
        y = 0.5 * THICKNESS_RATIO * (1.0 - THICKNESS_BIAS * c) * s + CAMBER_RATIO * s * s
        dx = -0.5 * s
        dy = (
            0.5 * THICKNESS_RATIO * (c - THICKNESS_BIAS * (c * c - s * s))
            + 2.0 * CAMBER_RATIO * s * c
        )
        tangent_len = hypot(dx, dy)
        x = chord * x + offset * dy / tangent_len
        y = chord * y - offset * dx / tangent_len
        points.append((cos_twist * x - sin_twist * y, sin_twist * x + cos_twist * y, z))
    return points


def section_wire(z, root_blend):
    return Wire(Edge.make_spline(section(z, root_blend), periodic=True))


def blade(root_blend):
    """Loft the airfoil and the quarter-round approximation separately."""
    span_stations = [
        root_blend + (SPAN_MM - root_blend) * i / SPAN_STEPS
        for i in range(SPAN_STEPS + 1)
    ]
    airfoil = Solid.make_loft([section_wire(z, root_blend) for z in span_stations])
    if root_blend > 0.0:
        blend_stations = [root_blend * (1.0 - cos(pi * i / 16.0)) for i in range(8)]
        blend_stations.append(root_blend)
        airfoil += Solid.make_loft([section_wire(z, root_blend) for z in blend_stations])

    root_section = section(0.0, root_blend)
    half_x = max(abs(x) for x, _, _ in root_section) + 1.5
    half_y = max(abs(y) for _, y, _ in root_section) + 2.5
    align = (Align.CENTER, Align.CENTER, Align.MAX)
    platform = Box(2.0 * half_x, 2.0 * half_y, PLATFORM_DEPTH_MM, align=align)
    stem = Pos(0, 0, -PLATFORM_DEPTH_MM) * Box(
        2.0 * (half_x - 2.0), 2.0 * (half_y - 2.0), ROOT_DEPTH_MM, align=align
    )
    return (platform + stem + airfoil).clean()


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", type=Path, default=Path("turbine-blade.step"))
    parser.add_argument("--root-blend-mm", type=float, default=2.5)
    args = parser.parse_args()
    if not 0.0 <= args.root_blend_mm < SPAN_MM:
        parser.error("--root-blend-mm must be nonnegative and smaller than the span")
    solid = blade(args.root_blend_mm)
    if not solid.is_valid or len(solid.solids()) != 1:
        raise RuntimeError("blade loft did not produce one valid solid")
    if not export_step(solid, args.output):
        raise RuntimeError(f"STEP export failed for {args.output}")


if __name__ == "__main__":
    main()

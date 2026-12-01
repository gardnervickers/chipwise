#!/usr/bin/env python3
"""Write a seeded vise-size prismatic part and its millimetre specification."""

import argparse
import json
import math
from pathlib import Path
import random
import re
import tempfile
from threading import Lock


_STEP_WRITE_LOCK = Lock()


def rounded_prism(x, y, z, length, width, radius, height):
    """Extrude a wire of straight edges and true circular corner arcs."""
    from OCC.Core.BRepBuilderAPI import (
        BRepBuilderAPI_MakeEdge,
        BRepBuilderAPI_MakeFace,
        BRepBuilderAPI_MakeWire,
    )
    from OCC.Core.BRepPrimAPI import BRepPrimAPI_MakePrism
    from OCC.Core.GC import GC_MakeArcOfCircle
    from OCC.Core.gp import gp_Pnt, gp_Vec

    wire = BRepBuilderAPI_MakeWire()
    corners = [
        (x + length / 2 - radius, y - width / 2 + radius),
        (x + length / 2 - radius, y + width / 2 - radius),
        (x - length / 2 + radius, y + width / 2 - radius),
        (x - length / 2 + radius, y - width / 2 + radius),
    ]

    def point(cx, cy, angle):
        radians = math.radians(angle)
        # Keep adjacent straight edges exactly axis-aligned at quarter turns.
        return gp_Pnt(cx + radius * round(math.cos(radians), 15),
                      cy + radius * round(math.sin(radians), 15), z)

    start = point(*corners[-1], 270)
    for (cx, cy), angle in zip(corners, (-90, 0, 90, 180), strict=True):
        first = point(cx, cy, angle)
        middle = point(cx, cy, angle + 45)
        last = point(cx, cy, angle + 90)
        wire.Add(BRepBuilderAPI_MakeEdge(start, first).Edge())
        arc = GC_MakeArcOfCircle(first, middle, last).Value()
        wire.Add(BRepBuilderAPI_MakeEdge(arc).Edge())
        start = last
    face = BRepBuilderAPI_MakeFace(wire.Wire()).Face()
    return BRepPrimAPI_MakePrism(face, gp_Vec(0, 0, height)).Shape()


def round_outer_edge(shape, kind, size, x, z):
    from OCC.Core.Bnd import Bnd_Box
    from OCC.Core.BRepBndLib import brepbndlib
    from OCC.Core.BRepFilletAPI import BRepFilletAPI_MakeChamfer, BRepFilletAPI_MakeFillet
    from OCC.Core.TopAbs import TopAbs_EDGE
    from OCC.Core.TopExp import TopExp_Explorer
    from OCC.Core.TopoDS import topods

    explorer = TopExp_Explorer(shape, TopAbs_EDGE)
    while explorer.More():
        edge = topods.Edge(explorer.Current())
        bounds = Bnd_Box()
        brepbndlib.AddOptimal(edge, bounds, False, False)
        xmin, _, zmin, xmax, _, zmax = bounds.Get()
        if (xmin, zmin, xmax, zmax) == (x, z, x, z):
            builder = (BRepFilletAPI_MakeChamfer(shape) if kind == "chamfer"
                       else BRepFilletAPI_MakeFillet(shape))
            builder.Add(size, edge)
            builder.Build()
            if not builder.IsDone():
                raise RuntimeError(f"Open CASCADE could not build the outer {kind}")
            return builder.Shape()
        explorer.Next()
    raise RuntimeError(f"Cannot find the upper +X edge for the {kind}")


def build_part(seed):
    try:
        from OCC.Core.BRepAlgoAPI import BRepAlgoAPI_Cut
        from OCC.Core.BRepCheck import BRepCheck_Analyzer
        from OCC.Core.BRepPrimAPI import (
            BRepPrimAPI_MakeBox,
            BRepPrimAPI_MakeCylinder,
            BRepPrimAPI_MakeSphere,
        )
        from OCC.Core.gp import gp_Ax2, gp_Dir, gp_Pnt
        from OCC.Core.TopAbs import TopAbs_SOLID
        from OCC.Core.TopExp import TopExp_Explorer
        from OCC.Core.TopoDS import topods
    except ImportError as error:
        raise RuntimeError("Load the STEP writer with nix develop .#trials") from error

    rng = random.Random(seed)
    length = rng.choice((96, 104, 112, 120))
    width = rng.choice((66, 72, 78, 84))
    blank = rng.choice(("plate", "block"))
    thickness = rng.randint(13, 16) if blank == "plate" else rng.randint(23, 31)
    x_max, y_max = length / 2, width / 2
    # Keep STEP coordinates and spec dimensions in the same suggested work frame.
    top, bottom = -1, -1 - thickness
    features = []

    def box(x, y, z, dx, dy, dz):
        return BRepPrimAPI_MakeBox(gp_Pnt(x, y, z), dx, dy, dz).Shape()

    def cylinder(x, y, z, diameter, height):
        axis = gp_Ax2(gp_Pnt(x, y, z), gp_Dir(0, 0, 1))
        return BRepPrimAPI_MakeCylinder(axis, diameter / 2, height).Shape()

    def cut(shape, cutter):
        result = BRepAlgoAPI_Cut(shape, cutter)
        if not result.IsDone():
            raise RuntimeError("Open CASCADE could not subtract a challenge feature")
        return result.Shape()

    part = box(-x_max, -y_max, bottom, length, width, thickness)

    # Features stay in disjoint regions so every size combination leaves a
    # continuous blank, full-depth silhouette and untouched lower-left corner.
    edge_kind = rng.choice(("shoulder", "chamfer", "fillet", None))
    if edge_kind == "shoulder":
        shoulder_width, depth = rng.randint(8, 13), rng.randint(3, 7)
        part = cut(part, box(x_max - shoulder_width, -y_max - 1, top - depth,
                             shoulder_width + 1, width + 2, depth + 1))
        features.append(dict(kind=edge_kind, side="+X", width_mm=shoulder_width,
                             span_mm=width, depth_mm=depth))
    elif edge_kind:
        size = rng.choice((0.75, 1.0, 1.5)) if edge_kind == "chamfer" else rng.randint(2, 4)
        part = round_outer_edge(part, edge_kind, size, x_max, top)
        dimension = {"leg_mm": size, "angle_deg": 45} if edge_kind == "chamfer" else {"radius_mm": size}
        features.append(dict(kind=edge_kind, edge="+X top", span_mm=width, **dimension))

    pocket_x, pocket_y = rng.randint(-12, -9), rng.randint(9, 12)
    pocket_length, pocket_width = rng.randint(34, 42), rng.randint(22, 26)
    radius, depth = rng.randint(3, 6), rng.randint(5, 8)
    pocket = rounded_prism(pocket_x, pocket_y, top - depth, pocket_length, pocket_width,
                           radius, depth + 1)
    features.append(dict(kind="rounded-pocket", center_mm=[pocket_x, pocket_y, top],
                         size_mm=[pocket_length, pocket_width], corner_radius_mm=radius, depth_mm=depth))
    if rng.choice((True, False)):
        diameter = rng.randint(8, 13)
        height = depth - 2
        # Make the retained cylindrical boss part of the pocket floor.
        pocket = cut(pocket, cylinder(pocket_x, pocket_y, top - depth - 1, diameter, height + 1))
        features.append(dict(kind="island", base_center_mm=[pocket_x, pocket_y, top - depth],
                             diameter_mm=diameter, height_mm=height))
    part = cut(part, pocket)

    for y, kind in zip((-17, 17), rng.sample(
            ("through-hole", "blind-hole", "counterbore", "tap-drill"), 2), strict=True):
        x = rng.randint(25, 27)
        through = kind in {"through-hole", "counterbore"}
        diameter = rng.choice((5, 6, 8))
        depth = thickness if through else rng.randint(7, thickness - 3)
        details = {}
        if kind == "counterbore":
            diameter = 6
            counter_diameter, counter_depth = rng.choice((10, 12)), rng.randint(3, 5)
            part = cut(part, cylinder(x, y, top - counter_depth, counter_diameter, counter_depth + 1))
            details = dict(counterbore_diameter_mm=counter_diameter, counterbore_depth_mm=counter_depth)
        elif kind == "tap-drill":
            thread, diameter = rng.choice((("M5 × 0.8", 4.2), ("M6 × 1", 5.0)))
            details = dict(thread=thread)
        # Give cutters 1 mm of overlap past the entry and through exit faces.
        extra = int(through)
        part = cut(part, cylinder(x, y, top - depth - extra, diameter, depth + 1 + extra))
        features.append(dict(kind=kind, center_mm=[x, y, top], diameter_mm=diameter,
                             depth_mm=depth, through=through, **details))

    if rng.choice((True, False)):
        sx, sy = 3, -20
        length_mm, width_mm, depth = rng.randint(18, 24), rng.randint(8, 10), rng.randint(3, 5)
        radius = width_mm / 2 - 1
        part = cut(part, rounded_prism(sx, sy, top - depth, length_mm, width_mm, radius, depth + 1))
        features.append(dict(kind="slot", center_mm=[sx, sy, top], size_mm=[length_mm, width_mm],
                             corner_radius_mm=radius, depth_mm=depth))

    if rng.randrange(4) == 0:
        radius, depth = 12, rng.choice((1.5, 2.0))
        center = [25, 0, top + radius - depth]
        part = cut(part, BRepPrimAPI_MakeSphere(gp_Pnt(*center), radius).Shape())
        features.append(dict(kind="spherical-recess", sphere_center_mm=center,
                             sphere_radius_mm=radius, depth_mm=depth))

    solids = TopExp_Explorer(part, TopAbs_SOLID)
    if not solids.More():
        raise RuntimeError(f"Seed {seed} did not produce a solid")
    solid = topods.Solid(solids.Current())
    solids.Next()
    if solids.More() or not BRepCheck_Analyzer(solid).IsValid():
        raise RuntimeError(f"Seed {seed} did not produce one valid solid")

    spec = {
        "seed": seed,
        "blank_kind": blank,
        "frame": "stock-top-center",
        "overall_mm": [length, width, thickness],
        "stock_box_mm": {
            "minimum": [-x_max - 2, -y_max - 2, bottom - 1],
            "maximum": [x_max + 2, y_max + 2, 0],
        },
        "feature_boxes_mm": {
            "exclude-region": {
                "minimum": [-x_max, -y_max, bottom],
                "maximum": [-x_max + 20, -y_max + 20, top],
            },
        },
        "features": features,
    }
    return solid, spec


def write_step(shape, path):
    from OCC.Core.APIHeaderSection import APIHeaderSection_MakeHeader
    from OCC.Core.IFSelect import IFSelect_RetDone
    from OCC.Core.Message import Message_Warning, message
    from OCC.Core.STEPControl import STEPControl_AsIs, STEPControl_Writer
    from OCC.Core.StepBasic import StepBasic_Product
    from OCC.Core.TCollection import TCollection_HAsciiString

    # Suppress transfer summaries so the orchestrator can print just the round path.
    printers = message.DefaultMessenger().Printers()
    levels = [(printers.Value(i), printers.Value(i).GetTraceLevel())
              for i in range(1, printers.Length() + 1)]
    try:
        for printer, level in levels:
            printer.SetTraceLevel(max(level, Message_Warning))
        writer = STEPControl_Writer()
        if writer.Transfer(shape, STEPControl_AsIs) != IFSelect_RetDone:
            raise RuntimeError("Open CASCADE could not transfer the challenge solid to STEP")
        model = writer.Model()
        # OCC's auto-generated product name includes a process-wide counter.
        product_name = TCollection_HAsciiString(path.stem)
        for index in range(1, model.NbEntities() + 1):
            item = model.Value(index)
            if item.DynamicType().Name() == "StepBasic_Product":
                product = StepBasic_Product.DownCast(item)
                product.SetId(product_name)
                product.SetName(product_name)
        header = APIHeaderSection_MakeHeader(model)
        header.SetName(TCollection_HAsciiString(path.name))
        # OCC normally writes the wall-clock time into FILE_NAME.
        header.SetTimeStamp(TCollection_HAsciiString("2000-01-01T00:00:00"))
        if writer.Write(str(path)) != IFSelect_RetDone:
            raise RuntimeError(f"Open CASCADE could not write {path.name}")
    finally:
        for printer, level in levels:
            printer.SetTraceLevel(level)


def generate_part(seed: int, output_dir: Path, part_id: str | None = None) -> tuple[Path, Path]:
    part_id = f"challenge-{seed}" if part_id is None else part_id
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", part_id):
        raise ValueError("Part ID must use letters, numbers, dots, underscores or hyphens")
    shape, spec = build_part(seed)
    spec = {"id": part_id, **spec}
    output_dir.mkdir(parents=True, exist_ok=True)
    step_path, spec_path = output_dir / f"{part_id}.step", output_dir / f"{part_id}.json"
    with tempfile.TemporaryDirectory(dir=output_dir) as directory:
        staged_step = Path(directory) / step_path.name
        staged_spec = Path(directory) / spec_path.name
        # STEP transfer uses a process-wide messenger and translator counter.
        with _STEP_WRITE_LOCK:
            write_step(shape, staged_step)
        staged_spec.write_text(json.dumps(spec, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        staged_step.replace(step_path)
        staged_spec.replace(spec_path)
    return step_path, spec_path


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--id", help="output basename (default: challenge-SEED)")
    args = parser.parse_args(argv)
    try:
        for path in generate_part(args.seed, args.output_dir.expanduser(), args.id):
            print(path)
    except (OSError, RuntimeError, ValueError) as error:
        parser.exit(1, f"make_challenge_part: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

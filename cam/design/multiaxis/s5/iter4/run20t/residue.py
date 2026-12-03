#!/usr/bin/env python3
"""Intersect traced front bodies with the final independent replay residue."""

import argparse
from bisect import bisect_left, bisect_right
from collections import defaultdict
import csv
import gzip
import json
import math
from pathlib import Path


REFUSAL = "S5_PREP_REFUSAL "
RETIRE = "S5_PREP_RETIRE "


def read_json(path):
    return json.loads(path.read_text())


def retirement_key(record):
    return record["level"], record["label"], record["path_points"], tuple(record["at"])


def trace_records(directory, sample):
    refusals = []
    prior = defaultdict(list)
    terminal = set()
    unmatched = defaultdict(int)
    ambiguous = defaultdict(int)
    raw = directory / sample / "plan.log"
    stream = raw.open() if raw.exists() else gzip.open(directory / f"{sample}.trace.log.gz", "rt")
    with stream:
        for line_number, line in enumerate(stream, 1):
            if line.startswith(REFUSAL):
                record = json.loads(line[len(REFUSAL):])
                refusals.append((line_number, record))
                prior[retirement_key(record)].append(line_number)
            elif line.startswith(RETIRE):
                record = json.loads(line[len(RETIRE):])
                matches = prior.pop(retirement_key(record), [])
                if matches:
                    terminal.add(matches[-1])
                if not matches:
                    unmatched[record["level"]] += 1
                if len(matches) > 1:
                    ambiguous[record["level"]] += 1
    return refusals, terminal, unmatched, ambiguous


def union_into(target, source):
    for row, bits in source.items():
        target[row] = target.get(row, 0) | bits


def count(mask):
    return sum(bits.bit_count() for bits in mask.values())


class Residue:
    def __init__(self, dump, receipt):
        self.radius = receipt["radius_mm"]
        self.pitch = receipt["pitch_r"] * self.radius
        self.origin = [coordinate * self.radius for coordinate in receipt["origin_r"]]
        self.col_offset = min(
            (left for path in ("patched", "kernel") for _, left, _ in receipt[path]["spans"]),
            default=0,
        )
        # The measured dumps use the same axis-aligned XY stock ring as the
        # replay receipt. Check that datum before projecting any traced body.
        for source, replay in zip(
            dump["section"]["stock_polylines"], receipt["stock_r"], strict=True
        ):
            for point, local in zip(source, replay, strict=True):
                if math.dist(point, [value * self.radius for value in local]) > 1e-6:
                    raise ValueError("trace section XY and replay receipt use different charts")
        self.patched = self.read_mask(receipt["patched"])
        self.kernel = self.read_mask(receipt["kernel"])
        self.rows = sorted(self.patched)

    def read_mask(self, path):
        mask = {}
        for row, left, right in path["spans"]:
            bits = ((1 << (right - left)) - 1) << (left - self.col_offset)
            mask[row] = mask.get(row, 0) | bits
        if not math.isclose(count(mask) * self.pitch**2, path["area_mm2"], abs_tol=1e-8):
            raise ValueError("replay span area differs from the receipt")
        return mask

    def measure(self, mask):
        residual = count(mask)
        common = sum((bits & self.kernel.get(row, 0)).bit_count() for row, bits in mask.items())
        return {
            "residual_cells": residual,
            "residual_mm2": residual * self.pitch**2,
            "kernel_cleared_cells": residual - common,
            "kernel_cleared_mm2": (residual - common) * self.pitch**2,
        }

    def cell_range(self, axis, low, high):
        origin = self.origin[axis]
        return (
            math.ceil((low - origin) / self.pitch - 0.5),
            math.floor((high - origin) / self.pitch - 0.5),
        )

    def column_mask(self, low, high):
        first, last = self.cell_range(0, low, high)
        first = max(0, first - self.col_offset)
        last -= self.col_offset
        if first > last:
            return 0
        return ((1 << (last - first + 1)) - 1) << first

    def sweep(self, points, closed):
        mask = {}
        for a, b in zip(points, points[1:]):
            self.add_chord(mask, a, b)
        if closed or len(points) == 1:
            self.add_chord(mask, points[-1], points[0])
        return mask

    def add_chord(self, mask, a, b):
        ax, ay = a
        bx, by = b
        dx, dy = bx - ax, by - ay
        radius = self.radius
        radius_squared = radius**2
        bounding_columns = self.column_mask(min(ax, bx) - radius, max(ax, bx) + radius)
        bottom, top = self.cell_range(1, min(ay, by) - radius, max(ay, by) + radius)
        first = bisect_left(self.rows, bottom)
        last = bisect_right(self.rows, top)
        y0 = self.origin[1] - ay
        normal_y = 0.0
        if abs(dy) > math.ulp(1.0):
            normal_y = radius * dx / math.hypot(dx, dy) * (1 if dy > 0 else -1)
        for row in self.rows[first:last]:
            already = mask.get(row, 0)
            remaining = self.patched[row] & bounding_columns & ~already
            if not remaining:
                continue
            # A horizontal capsule slice has its extrema on its end caps or
            # common tangents, matching eval/grid.rs's capsule_x_span.
            y = y0 + (row + 0.5) * self.pitch
            if abs(dy) > math.ulp(1.0):
                lt = min(1.0, max(0.0, (y - normal_y) / dy))
                rt = min(1.0, max(0.0, (y + normal_y) / dy))
                left = dx * lt - math.sqrt(max(0.0, radius_squared - (y - dy * lt)**2))
                right = dx * rt + math.sqrt(max(0.0, radius_squared - (y - dy * rt)**2))
            else:
                extent = math.sqrt(max(0.0, radius_squared - y**2))
                left, right = min(0.0, dx) - extent, max(0.0, dx) + extent
            covered = remaining & self.column_mask(ax + left, ax + right)
            if covered:
                mask[row] = already | covered


def sample_report(sample, levels, args, writer):
    lattices = {
        level: Residue(
            read_json(args.dumps / sample / f"level-{level}.json"),
            read_json(args.receipts / f"wavefront-{sample}" / "residue-data" / f"level-{level}.json"),
        )
        for level in levels
    }
    masks = defaultdict(dict)
    terminal_masks = defaultdict(dict)
    attempts = defaultdict(int)
    terminal_attempts = defaultdict(int)
    area_hits = defaultdict(int)
    records, terminal, unmatched, ambiguous = trace_records(args.traces, sample)
    for line_number, record in records:
        level, label, kind = (record[field] for field in ("level", "label", "class"))
        if label not in {"open", "closed"} or kind not in {"i", "ii", "iii", "iv", "v", "vi"}:
            raise ValueError(f"unexpected refusal class or label at {sample}:{line_number}")
        points = record.pop("points")
        if not points:
            raise ValueError(f"missing refused body at {sample}:{line_number}")
        residue = lattices[level]
        sweep = residue.sweep(points, label == "closed")
        retired = line_number in terminal
        keys = (
            (level, label, kind), (level, label, "all"),
            (level, "all", kind), (level, "all", "all"),
        )
        for key in keys:
            attempts[key] += 1
            area_hits[key] += bool(sweep)
            union_into(masks[key], sweep)
            if retired:
                terminal_attempts[key] += 1
                union_into(terminal_masks[key], sweep)
        diagnostics = record.get("diagnostics", {})
        start = diagnostics.get("start", {})
        lead = start.get("lead") or {}
        audit = diagnostics.get("audit") or {}
        seam_audit = diagnostics.get("omitted_clear_seam_audit") or {}
        writer.writerow({
            "sample": sample,
            "trace_line": line_number,
            "level": level,
            "label": label,
            "class": kind,
            "terminal": retired,
            "path_points": record["path_points"],
            "vertices": len(points),
            "centroid_x_mm": sum(point[0] for point in points) / len(points),
            "centroid_y_mm": sum(point[1] for point in points) / len(points),
            "wall": record["wall"],
            "finishing": record["finishing"],
            "radius_mm": record["radius_mm"],
            "band_mm": record["band_mm"],
            "aim_deg": record["aim_deg"],
            "ceiling_deg": record["ceiling_deg"],
            "start_shortfall_mm": lead.get("shortfall_mm"),
            "start_band_clear": lead.get("band_clear"),
            "route_band_clear": lead.get("route_band_clear"),
            "right_deg": lead.get("right_deg"),
            "left_deg": lead.get("left_deg"),
            "engagement_bucket": lead.get("bucket"),
            "first_outside_mm": start.get("outside_mm"),
            "maximum_outside_mm": start.get("outside_max_mm"),
            "best_stock_overlap_mm": start.get("best_sampled_stock_overlap_mm"),
            "existing_starts": diagnostics.get("existing_starts"),
            "existing_ends": diagnostics.get("existing_ends"),
            "true_clear_starts": start.get("true_clear_starts"),
            "true_clear_other_end": diagnostics.get("end", {}).get("true_clear_starts"),
            "cleared_extended_tangents": start.get("clear_on_extended_tangent"),
            "shortest_extension_mm": start.get("shortest_extension_mm"),
            "omitted_seam_proposals_tested": diagnostics.get("omitted_seam_proposals_tested"),
            "omitted_seam_chord_audit": seam_audit.get("chord"),
            "chord_audit": audit.get("chord"),
            "arrival_audit": audit.get("arrival"),
            **residue.measure(sweep),
        })

    result = []
    for level, residue in lattices.items():
        seen = {}
        overlap = {}
        for (index, label, kind), mask in masks.items():
            if index != level or label != "all" or kind == "all":
                continue
            for row, bits in mask.items():
                overlap[row] = overlap.get(row, 0) | (seen.get(row, 0) & bits)
            union_into(seen, mask)
        rows = []
        for key in sorted(attempts):
            index, label, kind = key
            if index != level:
                continue
            rows.append({
                "label": label,
                "class": kind,
                "refusals": attempts[key],
                "refusals_with_residue": area_hits[key],
                "terminal_refusals": terminal_attempts[key],
                "terminal_body": residue.measure(terminal_masks[key]),
                **residue.measure(masks[key]),
            })
        result.append({
            "sample": sample,
            "level": level,
            "final_reachable": residue.measure(residue.patched),
            "kernel_residue_mm2": count(residue.kernel) * residue.pitch**2,
            "cell_area_mm2": residue.pitch**2,
            "overlap_between_classes": residue.measure(overlap),
            "unmatched_retirements": unmatched[level],
            "ambiguous_retirement_matches": ambiguous[level],
            "refusals": rows,
        })
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dumps", type=Path, required=True)
    parser.add_argument("--receipts", type=Path, required=True)
    parser.add_argument("--traces", type=Path, required=True)
    parser.add_argument("--csv", type=Path, required=True)
    args = parser.parse_args()
    fields = (
        "sample", "trace_line", "level", "label", "class", "terminal", "path_points", "vertices",
        "centroid_x_mm", "centroid_y_mm", "wall", "finishing", "radius_mm", "band_mm",
        "aim_deg", "ceiling_deg", "start_shortfall_mm", "start_band_clear", "route_band_clear",
        "right_deg", "left_deg", "engagement_bucket", "first_outside_mm",
        "maximum_outside_mm", "best_stock_overlap_mm", "existing_starts", "existing_ends",
        "true_clear_starts", "true_clear_other_end", "cleared_extended_tangents",
        "shortest_extension_mm", "omitted_seam_proposals_tested", "omitted_seam_chord_audit",
        "chord_audit", "arrival_audit",
        "residual_cells", "residual_mm2",
        "kernel_cleared_cells", "kernel_cleared_mm2",
    )
    with args.csv.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        summary = sample_report("mold", (3, 4, 11, 12), args, writer)
        summary.extend(sample_report("bracket", (0,), args, writer))
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()

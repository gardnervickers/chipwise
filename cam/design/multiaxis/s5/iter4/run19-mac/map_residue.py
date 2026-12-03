#!/usr/bin/env python3
"""Classify connected regions from the S5 compare --residue-data receipts."""
import argparse
from collections import Counter
from collections.abc import Iterator
from dataclasses import dataclass
import json
from pathlib import Path

import numpy as np
from scipy import ndimage
from scipy.spatial import ConvexHull, cKDTree
from shapely.geometry import Polygon

AREA_MM2 = 5.0
AREA_R2 = 0.25
CONNECTED = np.ones((3, 3), dtype=bool)
CATEGORIES = (
    "funnel to a neck", "lobe tip", "bridge between lobes", "strip along a wall",
    "boss-top band", "slot end", "corner", "thin skin", "other",
)


@dataclass
class Geometry:
    """Section-local geometry in cutter radii, with no part or level inputs."""

    origin: np.ndarray
    pitch: float
    wall: cKDTree | None
    boss_side: np.ndarray
    open_edge: cKDTree | None

    @classmethod
    def from_receipt(cls, data):
        pitch = data["pitch_r"]
        rings = [np.asarray(ring) for ring in data["protected_r"] if len(ring) >= 3]
        polygons = [Polygon(ring) for ring in rings]
        positive = [signed_area(ring) > 0 for ring in rings]
        outside = [ring for ring, keep in zip(polygons, positive) if keep]
        outer_keep = max(outside, key=lambda ring: ring.area, default=None)
        wall_points, boss_side = [], []
        for ring, polygon, keep in zip(rings, polygons, positive):
            # A contained island or a separate positive keep component.
            nested = any(
                hole.area > polygon.area and hole.covers(polygon.representative_point())
                for hole, is_keep in zip(polygons, positive) if not is_keep
            )
            boss = keep and (nested or polygon is not outer_keep)
            samples = sample_edges(ring, pitch * 2, closed=True)
            wall_points.extend(samples)
            boss_side.extend([boss] * len(samples))
        open_points = [
            sample_edges(np.asarray(edge), pitch * 2)
            for kind, edge in data["edges_r"] if kind == "Open" and len(edge) >= 2
        ]
        return cls(
            np.asarray(data["origin_r"]), pitch,
            cKDTree(wall_points) if wall_points else None, np.asarray(boss_side, dtype=bool),
            cKDTree(np.concatenate(open_points)) if open_points else None,
        )

    def points(self, ij):
        return self.origin + (ij[:, ::-1] + 0.5) * self.pitch


def signed_area(ring):
    x, y = ring.T
    return (x @ np.roll(y, -1) - y @ np.roll(x, -1)) / 2


def sample_edges(points, pitch, closed=False):
    if closed:
        points = np.concatenate((points, points[:1]))
    edges = []
    for a, b in zip(points[:-1], points[1:]):
        count = max(1, int(np.ceil(np.linalg.norm(b - a) / pitch)))
        edges.append(a + np.arange(count + 1)[:, None] / count * (b - a))
    return np.concatenate(edges)


def masks(data):
    spans = [s for mode in ("kernel", "patched") for s in data[mode]["spans"]]
    if not spans:
        return np.zeros((2, 0, 0), dtype=bool), np.zeros(2, dtype=int)
    first = np.array([min(s[0] for s in spans), min(s[1] for s in spans)])
    last = np.array([max(s[0] for s in spans) + 1, max(s[2] for s in spans)])
    result = np.zeros((2, *(last - first)), dtype=bool)
    for mode, bitmap in zip(("patched", "kernel"), result):
        for y, left, right in data[mode]["spans"]:
            bitmap[y - first[0], left - first[1]:right - first[1]] = True
        measured = bitmap.sum() * (data["pitch_r"] * data["radius_mm"]) ** 2
        if not np.isclose(measured, data[mode]["area_mm2"], rtol=0, atol=1e-8):
            raise ValueError(f"{mode} bitmap area {measured} differs from replay")
    return result, first


def components(bitmap, limit) -> Iterator[tuple[tuple[slice, slice], np.ndarray]]:
    if not bitmap.any():
        return
    labels, count = ndimage.label(bitmap, structure=CONNECTED)
    sizes = np.bincount(labels.ravel(), minlength=count + 1)
    for label, window in enumerate(ndimage.find_objects(labels), 1):
        if sizes[label] > limit:
            yield window, labels[window] == label


def deep_cores(mask, distance, pitch):
    # Detect an interior saddle between two substantial lobes. Ignore narrow
    # spurs and use a relative erosion so the same test works at different widths.
    peak = distance.max()
    if peak < 0.5:
        return 0
    core = mask & (distance >= 0.62 * peak)
    centres = []
    for window, component in components(core, 0.12 / pitch**2):
        positions = np.argwhere(component) + [part.start for part in window]
        centres.append(positions.mean(axis=0) * pitch)
    if len(centres) < 2:
        return len(centres)
    return len(centres) if max(
        np.linalg.norm(a - b) for i, a in enumerate(centres) for b in centres[:i]
    ) >= 1.0 else 1


def descriptors(cells, mask, geometry):
    points = geometry.points(cells)
    centroid = points.mean(axis=0)
    centred = points - centroid
    values, axes = np.linalg.eigh(centred.T @ centred / len(points))
    elongation = np.sqrt((values[1] + geometry.pitch**2 / 12) /
                         (values[0] + geometry.pitch**2 / 12))
    axial = centred @ axes[:, 1]
    long = np.ptp(axial) + geometry.pitch
    # Five equal longitudinal bins. Area / bin length gives mean stock width.
    position = (axial - axial.min() + geometry.pitch / 2) / long
    width = np.histogram(position, bins=np.linspace(0, 1, 6))[0] * (
        geometry.pitch**2 / (long / 5)
    )
    if tuple(width[::-1]) < tuple(width):
        width = width[::-1]
    taper = min(width[0], width[-1]) / max(width[1:4])
    distance = ndimage.distance_transform_edt(np.pad(mask, 1))[1:-1, 1:-1] * geometry.pitch
    q90_width = 2 * np.quantile(distance[mask], 0.9)
    hull_area = ConvexHull(points).volume if np.linalg.matrix_rank(centred) == 2 else 0
    area = len(cells) * geometry.pitch**2
    solidity = min(1.0, area / hull_area) if hull_area else 1.0

    wall_fraction = boss_fraction = open_fraction = opposed = endwall = normal_spread = 0.0
    if geometry.wall is not None:
        dist, index = geometry.wall.query(points)
        near = dist <= 0.24
        wall_fraction = float(near.mean())
        boss_fraction = float(np.mean(near & geometry.boss_side[index]))
        # Nearest wall direction is an unsigned corner descriptor. The
        # side-balance descriptor tests for two facing walls across a slot.
        n = geometry.wall.data[index[near]] - points[near]
        norm = np.linalg.norm(n, axis=1)
        n = n[norm > geometry.pitch / 4] / norm[norm > geometry.pitch / 4, None]
        if len(n):
            t, s = (n @ axes).T
            opposed = min(np.sum(t < -0.65), np.sum(t > 0.65)) / len(n)
            endwall = np.mean(np.abs(s) > 0.75)
            normal_spread = 1 - np.linalg.norm(np.mean(n, axis=0))
    if geometry.open_edge is not None:
        open_fraction = np.mean(geometry.open_edge.query(points)[0] <= 0.24)
    return {
        "centroid_r": centroid.tolist(),
        "axis": axes[:, 1].tolist(),
        "bounds_r": [points.min(axis=0).tolist(), points.max(axis=0).tolist()],
        "length_r": float(long),
        "width_profile_r": width.tolist(),
        "local_width_p90_r": float(q90_width),
        "local_width_max_r": float(2 * distance.max()),
        "elongation": float(elongation),
        "taper": float(taper),
        "solidity": float(solidity),
        "wall_fraction": float(wall_fraction),
        "boss_fraction": float(boss_fraction),
        "open_fraction": float(open_fraction),
        "opposing_wall_balance": float(opposed),
        "endwall_fraction": float(endwall),
        "normal_spread": float(normal_spread),
        "deep_cores": deep_cores(mask, distance, geometry.pitch),
    }


def classify(d):
    """Priority rules apply to every component in either planner result."""
    width = d["local_width_p90_r"]
    wall = d["wall_fraction"]
    elongation = d["elongation"]
    tapered = elongation >= 1.20 and d["taper"] < 0.47
    if width <= 0.25:
        return "thin skin"
    if d["boss_fraction"] >= 0.24 and width <= 1.4:
        return "boss-top band"
    if d["deep_cores"] >= 2:
        return "bridge between lobes"
    if (elongation >= 1.35 and width <= 1.6 and d["opposing_wall_balance"] >= 0.16
            and d["endwall_fraction"] >= 0.13):
        return "slot end"
    if tapered and d["solidity"] < 0.80 and width >= 0.55 and wall >= 0.08:
        return "funnel to a neck"
    if elongation >= 2.3 and width <= 1.1 and wall + d["open_fraction"] >= 0.27:
        return "strip along a wall"
    if wall >= 0.22 and d["normal_spread"] >= 0.24 and width <= 0.9:
        return "corner"
    if tapered or (d["solidity"] >= 0.82 and 0.42 <= width <= 2.0 and wall >= 0.09):
        return "lobe tip"
    return "other"


@dataclass
class KernelPath:
    stations: np.ndarray
    weights: np.ndarray
    angles: np.ndarray
    families: np.ndarray

    @classmethod
    def from_receipt(cls, receipt, pitch):
        strokes = receipt["strokes"]
        if not strokes:
            return cls(np.empty((0, 2)), np.empty(0), np.empty(0), np.empty(0, dtype=str))
        segments = np.asarray([(a, b) for _, _, a, b, _ in strokes])
        length = np.linalg.norm(segments[:, 1] - segments[:, 0], axis=1)
        repeats = np.maximum(1, np.ceil(length / pitch).astype(int))
        indices = np.repeat(np.arange(len(strokes)), repeats)
        cumulative = np.cumsum(repeats)
        fractions = (np.arange(len(indices)) - np.repeat(cumulative - repeats, repeats) + 0.5)
        fractions /= repeats[indices]
        stations = segments[indices, 0] + fractions[:, None] * (
            segments[indices, 1] - segments[indices, 0]
        )
        pass_by_chord = {
            chord: row["family"]
            for row in receipt["passes"]
            for chord in range(row["first_chord"], row["last_chord"] + 1)
        }
        families = np.asarray([
            "entry ramp" if kind == "Ramp" else (
                "lead" if kind == "Lead" else pass_by_chord.get(chord, "unclassified")
            )
            for chord, kind, _, _, _ in strokes
        ])
        return cls(
            stations, length[indices] / repeats[indices],
            np.asarray([s[4] for s in strokes])[indices], families[indices],
        )

    def measure(self, points, radius):
        # The cutter footprint must meet the component. An entire coalesced
        # stroke may not qualify, so localize the length at R/64 or finer.
        low, high = points.min(axis=0) - 1, points.max(axis=0) + 1
        nearby = np.flatnonzero(np.all((low <= self.stations) & (self.stations <= high), axis=1))
        inside = cKDTree(points).query(self.stations[nearby], distance_upper_bound=1.0)[0]
        local = nearby[np.isfinite(inside) & (self.angles[nearby] > 0)]
        family_length = Counter()
        histogram = Counter()
        for i in local:
            family = self.families[i]
            length = self.weights[i] * radius
            family_length[family] += length
            if family not in {"entry ramp", "lead"}:
                histogram[float(self.angles[i])] += length
        return family_length, histogram


def engagement(hist):
    target = 0.95 * sum(hist.values())
    cumulative = 0
    for angle in sorted(hist):
        cumulative += hist[angle]
        if cumulative >= target:
            return angle, max(hist)
    return None, None


def analyze(data, sample, level):
    bitmaps, origin = masks(data)
    patched, kernel = bitmaps
    radius = data["radius_mm"]
    geometry = Geometry.from_receipt(data)
    area_cell = (geometry.pitch * radius)**2
    settings = (AREA_MM2 / area_cell, AREA_R2 / geometry.pitch**2)
    kernel_only = kernel & ~patched
    groups = []
    path = KernelPath.from_receipt(data["kernel"], geometry.pitch)
    for name, bitmap in (("patched", patched), ("kernel only", kernel_only)):
        for window, component in components(bitmap, min(settings)):
            ij = origin + np.array([part.start for part in window]) + np.argwhere(component)
            count = len(ij)
            details = descriptors(ij, component, geometry)
            family, hist = path.measure(geometry.points(ij), radius)
            p95, peak = engagement(hist)
            groups.append({
                "sample": sample, "level": level, "scope": name, "class": classify(details),
                "component_mm2": count * area_cell,
                "patched_mm2": count * area_cell if name == "patched" else 0.0,
                "kernel_mm2": np.count_nonzero(kernel[window] & component) * area_cell,
                "kernel_leaves_residue": bool(np.any(kernel[window] & component)),
                "above_5_mm2": bool(count > settings[0]),
                "above_cutter_cutoff": bool(count > settings[1]),
                "geometry": details,
                "kernel_family_mm": dict(family),
                "kernel_engagement_p95_deg": p95,
                "kernel_engagement_max_deg": peak,
                "kernel_engagement_length_by_deg": dict(hist),
            })
    groups.sort(key=lambda g: (g["scope"] != "patched", -g["component_mm2"],
                               g["geometry"]["centroid_r"]))
    selected = {}
    for label, flag in (("physical", "above_5_mm2"), ("cutter", "above_cutter_cutoff")):
        eligible = [g for g in groups if g[flag]]
        selected[label] = {
            "patched_regions": sum(g["scope"] == "patched" for g in eligible),
            "kernel_only_regions": sum(g["scope"] == "kernel only" for g in eligible),
            "patched_mm2": sum(g["patched_mm2"] for g in eligible),
            "kernel_mm2": sum(g["kernel_mm2"] for g in eligible),
        }
    for index, group in enumerate(groups, 1):
        group["region"] = index
    return {
        "sample": sample, "level": level, "radius_mm": radius,
        "patched_mm2": np.count_nonzero(patched) * area_cell,
        "kernel_mm2": np.count_nonzero(kernel) * area_cell,
        "overlap_mm2": np.count_nonzero(kernel & patched) * area_cell,
        "patched_only_mm2": np.count_nonzero(patched & ~kernel) * area_cell,
        "kernel_only_mm2": np.count_nonzero(kernel_only) * area_cell,
        "selected": selected,
        "regions": groups,
    }


def plot_crop(file, data, region):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.collections import LineCollection
    from matplotlib.colors import ListedColormap
    from matplotlib.lines import Line2D
    from matplotlib.patches import Circle, Patch

    radius = data["radius_mm"]
    bounds = np.array(region["geometry"]["bounds_r"])
    low, high = (bounds + np.asarray([[-1.4], [1.4]])) * radius
    bitmaps, start = masks(data)
    patched, kernel = bitmaps
    pitch = data["pitch_r"]
    target = patched if region["scope"] == "patched" else kernel & ~patched
    labels, _ = ndimage.label(target, structure=CONNECTED)
    # The reported mean identifies the exact component, including concave
    # components whose mean is outside of the bitmap.
    candidates = range(1, labels.max() + 1)
    centres = ndimage.center_of_mass(target, labels, candidates)
    means = np.asarray(data["origin_r"]) + (np.asarray(centres)[:, ::-1] + start[::-1] + 0.5) * pitch
    closest = np.linalg.norm(means - region["geometry"]["centroid_r"], axis=1).argmin() + 1
    target = labels == closest
    colors = ["#ffffff", "#ed8889", "#f4c464", "#8c72c9"]
    extent_lo = (np.asarray(data["origin_r"]) + start[::-1] * pitch) * radius
    extent_hi = extent_lo + np.array(patched.shape[::-1]) * pitch * radius
    aspect = (high[1] - low[1]) / (high[0] - low[0])
    fig, ax = plt.subplots(figsize=(8.8, np.clip(7.5 * aspect + 1.3, 3.3, 6.6)),
                           layout="constrained")
    codes = patched.astype(np.uint8) + 2 * kernel.astype(np.uint8)
    ax.imshow(
        np.ma.masked_equal(codes, 0), origin="lower", interpolation="nearest",
        cmap=ListedColormap(colors), vmin=0, vmax=3,
        extent=(extent_lo[0], extent_hi[0], extent_lo[1], extent_hi[1]), alpha=0.82,
    )
    coords = extent_lo + (np.argwhere(target)[:, ::-1] + 0.5) * pitch * radius
    ax.scatter(*coords.T, s=0.45, color="#1d2032", alpha=0.12, edgecolor="none")
    walls = [np.asarray(ring + ring[:1]) * radius for ring in data["protected_r"]]
    open_edges = [np.asarray(edge) * radius for kind, edge in data["edges_r"] if kind == "Open"]
    ax.add_collection(LineCollection(walls, colors="#414854", linewidths=1.15))
    ax.add_collection(LineCollection(open_edges, colors="#989ca3", linestyles=":", linewidths=1.1))
    path_colors = {"kernel": "#146dce", "patched": "#137d5f"}
    for mode, color in path_colors.items():
        strokes = np.array([(a, b) for _, _, a, b, _ in data[mode]["strokes"]]) * radius
        if strokes.size:
            in_crop = np.all((np.max(strokes, axis=1) >= low) &
                             (np.min(strokes, axis=1) <= high), axis=1)
            ax.add_collection(LineCollection(strokes[in_crop], colors=color, linewidths=0.9,
                                             linestyles="--" if mode == "patched" else "-",
                                             alpha=0.8))
    ax.set(xlim=(low[0], high[0]), ylim=(low[1], high[1]), aspect="equal",
           xlabel="Section frame (mm)", ylabel="Section frame (mm)")
    ax.add_patch(Circle(low + 1.12 * radius, radius, linewidth=1.0, linestyle=":",
                        edgecolor="#272d39", facecolor="none", zorder=5))
    ax.set_title(f"{region['class'].capitalize()} · {region['sample'].capitalize()} L{region['level']}"
                 f" · Region {region['region']}\n"
                 f"Patched {region['patched_mm2']:.1f} mm² · "
                 f"Kernel {region['kernel_mm2']:.1f} mm² · "
                 f"Tool Ø{2 * radius:g} mm")
    fig.legend(handles=[
        Line2D([0], [0], color=path_colors["kernel"], label="Kernel passes"),
        Line2D([0], [0], color=path_colors["patched"], linestyle="--", label="Patched passes"),
        Patch(facecolor=colors[1], label="Patched residue"),
        Patch(facecolor=colors[2], label="Kernel residue"),
        Patch(facecolor=colors[3], label="Shared residue"),
    ], loc="outside lower center", ncol=3, frameon=False, fontsize=9)
    fig.savefig(file, dpi=150)
    plt.close(fig)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan_root", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--pictures", type=Path)
    args = parser.parse_args()
    rows, files = [], {}
    for file in sorted(args.plan_root.glob("*/residue-data/level-*.json")):
        sample = file.parents[1].name
        level = int(file.stem.rsplit("-", 1)[-1])
        files[(sample, level)] = file
        try:
            data = json.loads(file.read_text())
            if "patched" not in data:
                raise ValueError(json.dumps(data))
            rows.append(analyze(data, sample, level))
        except (OSError, ValueError, ArithmeticError, RuntimeError, KeyError, TypeError) as error:
            rows.append({"sample": sample, "level": level, "gap": str(error)})
    if not rows:
        parser.error(f"no residue-data receipts under {args.plan_root}")
    rows.sort(key=lambda row: (row["sample"], row["level"]))
    args.out.write_text(json.dumps(rows, indent=2, allow_nan=False) + "\n")
    if args.pictures:
        args.pictures.mkdir(parents=True, exist_ok=True)
        for label in CATEGORIES:
            group = max((
                r for row in rows for r in row.get("regions", []) if r["class"] == label
            ), key=lambda r: (r["patched_mm2"] > 0, r["component_mm2"]), default=None)
            if group is not None:
                path = args.pictures / (label.replace(" ", "-") + ".png")
                plot_crop(path, json.loads(files[group["sample"], group["level"]].read_text()), group)


if __name__ == "__main__":
    main()

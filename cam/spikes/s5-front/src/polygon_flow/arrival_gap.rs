use super::*;

/// Project skipped sweeps on the removable section and remove the footprint of
/// the motion that actually ran. Overlapping skipped passes form one region.
pub(crate) fn missed_arrival_gaps(
    level: &Level,
    stock: &ClearedColumns,
    skipped: &[Vec<Point>],
) -> Vec<LevelGap> {
    let Some((lo, hi)) = crate::section::bounds(skipped) else {
        return Vec::new();
    };
    let radius = level.tool_radius;
    let skipped: Paths64 = skipped
        .iter()
        .flat_map(|path| sweep(&path.iter().copied().map(scaled).collect(), radius))
        .collect();
    let target = rings(&level.section.removable_polylines);
    let missed = intersect_64(&skipped, &target, FillRule::NonZero);
    if missed.is_empty() {
        return Vec::new();
    }
    let cleared: Paths64 = stock
        .floor_sweeps(level.depth)
        .filter(|&[a, b]| {
            (0..2).all(|i| {
                a[i].max(b[i]) >= lo[i] - 2.0 * radius && a[i].min(b[i]) <= hi[i] + 2.0 * radius
            })
        })
        .flat_map(|edge| offset(&vec![edge.map(scaled).to_vec()], radius, EndType::Round))
        .collect();
    let remaining = difference_64(&missed, &cleared, FillRule::NonZero);
    pocket::components(&remaining)
        .into_iter()
        .filter(|part| area_paths(part) > (SAG * GRID).powi(2))
        .map(|part| Gap::new(AdaptiveGapReason::NoCertifiedArrival, &part))
        .map(|gap| LevelGap {
            reason: gap.reason,
            area_mm2: gap.area_mm2,
            rings: gap.polylines,
            depth: level.depth,
        })
        .collect()
}

use super::*;

/// What skipped passes were to remove and the stock still holds:
/// `standing` is the section of the real stock at the level's depth after
/// the level's accepted motion. Overlapping skipped passes form one region.
pub(crate) fn uncut_gaps(
    level: &Level,
    standing: &[Vec<Point>],
    skipped: &[Vec<Point>],
) -> Vec<LevelGap> {
    let radius = level.tool_radius;
    let skipped: Paths64 = skipped
        .iter()
        .flat_map(|path| sweep(&path.iter().copied().map(scaled).collect(), radius))
        .collect();
    let target = rings(&level.section.removable_polylines);
    let missed = intersect_64(&skipped, &target, FillRule::NonZero);
    let remaining = intersect_64(&missed, &rings(standing), FillRule::NonZero);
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

/// Whether `pass` would cut what an earlier, skipped pass was planned to
/// remove. `earlier` are the level's passes before the skipped ones, in
/// order; a pass planned after a skipped neighbour would take its width too.
pub(crate) fn takes_skipped_load(
    radius: f64,
    earlier: &[&[Point]],
    skipped: &[&[Point]],
    pass: &[Point],
) -> bool {
    let swept = |paths: &[&[Point]]| -> Paths64 {
        paths
            .iter()
            .flat_map(|path| sweep(&path.iter().copied().map(scaled).collect(), radius))
            .collect()
    };
    let missing = difference_64(&swept(skipped), &swept(earlier), FillRule::NonZero);
    let taken = intersect_64(&swept(&[pass]), &missing, FillRule::NonZero);
    area_paths(&taken) / GRID.powi(2) > SKIPPED_LOAD_MM2
}

/// Overlap with a skipped pass's own removal that counts as taking its load.
const SKIPPED_LOAD_MM2: f64 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle(x: [f64; 2], y: [f64; 2]) -> Vec<Point> {
        vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]]
    }

    /// A skipped pass is reported only where the stock still stands.
    #[test]
    fn uncut_report_follows_the_standing_stock() {
        let blank = rectangle([-20.0, 20.0], [-20.0, 20.0]);
        let level = Level {
            level: 0,
            top: 0.0,
            depth: -2.0,
            tool_radius: 1.0,
            stepover: 0.15,
            max_engagement_rad: 0.7,
            trochoid: true,
            section: Section {
                stock_polylines: vec![blank.clone()],
                removable_polylines: vec![blank],
                centre_domain_polylines: vec![],
                wall_offset_polylines: vec![],
                protected_polylines: vec![],
            },
        };
        // The pass was to sweep a 2 mm wide strip 12 mm long.
        let skipped = vec![vec![[-5.0, 0.0], [5.0, 0.0]]];
        let area = |gaps: &[LevelGap]| gaps.iter().map(|gap| gap.area_mm2).sum::<f64>();

        let whole = uncut_gaps(&level, &level.section.stock_polylines, &skipped);
        assert!((area(&whole) - (20.0 + std::f64::consts::PI)).abs() < 0.1);
        assert_eq!(whole[0].reason, AdaptiveGapReason::NoCertifiedArrival);
        assert_eq!(whole[0].depth, -2.0);

        // Other motion has since cut everything left of x = 0.
        let right = vec![rectangle([0.0, 20.0], [-20.0, 20.0])];
        let half = uncut_gaps(&level, &right, &skipped);
        assert!((area(&half) - (10.0 + 0.5 * std::f64::consts::PI)).abs() < 0.1);

        assert!(uncut_gaps(&level, &[], &skipped).is_empty());
    }
}

use super::*;

impl LevelGap {
    pub(super) fn new(reason: AdaptiveGapReason, paths: &Paths64, depth: f64) -> Self {
        Self {
            reason,
            area_mm2: area_paths(paths) / GRID.powi(2),
            rings: polylines(paths),
            depth,
        }
    }
}

pub(super) fn components(paths: &Paths64) -> Vec<Paths64> {
    let mut tree = PolyTree64::new();
    boolean_op_tree_64(
        ClipType::Union,
        FillRule::NonZero,
        paths,
        &Vec::new(),
        &mut tree,
    );
    tree.nodes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|&(index, _)| !tree.is_hole(index))
        .map(|(_, node)| {
            std::iter::once(node.polygon().clone())
                .chain(
                    node.children()
                        .iter()
                        .map(|&child| tree.nodes[child].polygon().clone()),
                )
                .collect()
        })
        .collect()
}

pub(super) fn unreachable(level: &Level, domain: &Paths64) -> Vec<LevelGap> {
    let target = rings(&level.section.removable_polylines);
    let radius = level.tool_radius;
    let reach = offset(domain, radius + SAG, EndType::Polygon);
    let skipped = difference_64(&target, &reach, FillRule::NonZero);
    components(&skipped)
        .into_iter()
        // Ignore polygon-sag scallops within the section approximation.
        .filter(|part| area_paths(part) > (radius * SAG * GRID.powi(2)))
        .map(|part| LevelGap::new(AdaptiveGapReason::OutsideToolReach, &part, level.depth))
        .collect()
}

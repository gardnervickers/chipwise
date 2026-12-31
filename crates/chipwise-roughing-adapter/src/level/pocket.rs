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

/// A local refusal is evidence about a ramp only if every legal centre
/// that could cut this stock is trapped inside the patch. A narrow slot
/// can otherwise be reached from nearby air, or by a long racetrack.
pub(super) fn entry_reason(
    patch: &Paths64,
    domain: &Paths64,
    radius: f64,
    clearance: f64,
) -> AdaptiveGapReason {
    use chipwise_geom::{Aabb2, Point2};

    let near = offset(patch, radius + 2. * SAG, EndType::Polygon);
    let sites = intersect_64(domain, &near, FillRule::NonZero);
    if sites.is_empty() || !difference_64(&sites, patch, FillRule::NonZero).is_empty() {
        return AdaptiveGapReason::NoCuttingFront;
    }
    // A disc about the box centre contains the polygon if it contains
    // every vertex. Only rule out entry if even this outer bound is small.
    let points = sites.iter().flatten().map(|&p| Point2::from_array(mm(p)));
    let middle = Aabb2::from_points(points.clone()).center();
    let bound = points.map(|p| p.distance(middle)).fold(0., f64::max);
    if bound + SAG < chipwise_adaptive::min_entry_radius(radius, clearance) {
        AdaptiveGapReason::NoRampRoom
    } else {
        AdaptiveGapReason::NoCuttingFront
    }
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

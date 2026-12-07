use super::*;

pub struct Gap {
    pub reason: AdaptiveGapReason,
    pub area_mm2: f64,
    /// Closed XY rings in the level chart. Opposite winding denotes holes.
    pub polylines: Vec<Vec<Point>>,
}

impl Gap {
    pub(super) fn new(reason: AdaptiveGapReason, paths: &Paths64) -> Self {
        Self {
            reason,
            area_mm2: area_paths(paths) / GRID.powi(2),
            polylines: paths
                .iter()
                .map(|p| p.iter().copied().map(mm).collect())
                .collect(),
        }
    }

    pub(super) fn no_helix(component: &Paths64) -> Self {
        Self::new(AdaptiveGapReason::NoLegalHelix, component)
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

fn nominal_reach(section: &Section, radius: f64) -> Paths64 {
    offset(
        &rings(&section.centre_domain_polylines),
        radius + SAG,
        EndType::Polygon,
    )
}

pub(super) fn unreachable(section: &Section, radius: f64, inset: &Paths64) -> Vec<Gap> {
    let target = rings(&section.removable_polylines);
    let domain = rings(&section.centre_domain_polylines);
    let reach = nominal_reach(section, radius);
    let skipped = difference_64(&target, &reach, FillRule::NonZero);
    let mut gaps: Vec<_> = components(&skipped)
        .into_iter()
        // Ignore polygon-sag scallops within the section approximation.
        .filter(|part| area_paths(part) > (radius * SAG * GRID.powi(2)))
        .map(|part| Gap::new(AdaptiveGapReason::OutsideToolReach, &part))
        .collect();
    for component in components(&domain) {
        if intersect_64(&component, inset, FillRule::NonZero).is_empty() {
            gaps.push(Gap::no_helix(&component));
        }
    }
    gaps
}

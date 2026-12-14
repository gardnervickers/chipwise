//! Adaptive Wavefront level planning on the guided-front kernel, and the
//! stock a level leaves.

use clipper2_rust::{
    ClipType, EndType, FillRule, JoinType, Path64, Paths64, Point64, PointInPolygonResult,
    PolyTree64, area_paths, boolean_op_tree_64, difference_64, inflate_paths_64, intersect_64,
    point_in_polygon, union_64, union_subjects_64,
};

use chipwise_cam::engine::AdaptiveGapReason;

use crate::{
    Level, LevelPlan, LevelPlanner, Point, Section,
    section::{HelixEntry, LevelGap},
};

mod arrival_gap;
mod guided;
mod pocket;
mod strip;

pub(crate) use arrival_gap::{takes_skipped_load, uncut_gaps};
use pocket::Gap;
const GRID: f64 = 100_000.0;
const SAG: f64 = 0.008;
const WALL_MARGIN: f64 = 4.0 * SAG;

/// Adaptive Wavefront's level planner.
pub struct PolygonFlow;

impl LevelPlanner for PolygonFlow {
    fn plan(&self, level: &Level) -> Result<LevelPlan, String> {
        level.validate(&[])?;
        guided::plan(level, None)
    }

    fn plan_taper_wall(&self, level: &Level) -> Result<LevelPlan, String> {
        level.validate(&[])?;
        // The full-pocket front's coarse distance field can drop strips that
        // remain only on the wall after a deeper cut. Refine the lattice
        // once for that cleanup. Engagement and audit limits are unchanged.
        guided::plan(level, Some(level.tool_radius / 256.0))
    }
}

/// `rings`, a region of a level's section, limited to the stock that still
/// stands there. Both are nonzero-filled rings.
pub(crate) fn standing(region: &[Vec<Point>], stock: &[Vec<Point>]) -> Vec<Vec<Point>> {
    intersect_64(&rings(region), &rings(stock), FillRule::NonZero)
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
        .collect()
}

/// `region` without what lies in `protected`.
pub(crate) fn beside(region: &[Vec<Point>], protected: &[Vec<Point>]) -> Vec<Vec<Point>> {
    difference_64(&rings(region), &rings(protected), FillRule::NonZero)
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
        .collect()
}

/// The union of two regions given as rings.
pub(crate) fn joined(a: &[Vec<Point>], b: &[Vec<Point>]) -> Vec<Vec<Point>> {
    union_64(&rings(a), &rings(b), FillRule::NonZero)
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
        .collect()
}

/// Where a tool centre may travel to reach `region`: within `margin` of
/// it, outside `wall`.
pub(crate) fn approached(
    region: &[Vec<Point>],
    margin: f64,
    wall: &[Vec<Point>],
) -> Vec<Vec<Point>> {
    difference_64(
        &offset(&rings(region), margin, EndType::Polygon),
        &rings(wall),
        FillRule::NonZero,
    )
    .iter()
    .map(|path| path.iter().copied().map(mm).collect())
    .collect()
}

/// [standing] for the region a level is to remove, without the pieces
/// nowhere wider than twice `rim`. The stock's footprint is sampled, good
/// sideways to a cell, so beside a finished cut it can reach a little into
/// the region; a strip that thin is not stock a pass can be planned for.
pub(crate) fn standing_removable(
    region: &[Vec<Point>],
    stock: &[Vec<Point>],
    rim: f64,
) -> Vec<Vec<Point>> {
    let left = intersect_64(&rings(region), &rings(stock), FillRule::NonZero);
    pocket::components(&left)
        .into_iter()
        .filter(|part| !offset(part, -rim, EndType::Polygon).is_empty())
        .flatten()
        .map(|path| path.into_iter().map(mm).collect())
        .collect()
}

/// `section` under stock that an earlier level left because no pass could
/// arrive at it: the tool would have to come down through that stock, so
/// nothing under it is to be removed, and the tool centre keeps its radius
/// away from it.
pub(crate) fn shadowed(section: &Section, shadow: &[Vec<Point>], radius: f64) -> Section {
    let shadow = union_64(&rings(shadow), &Paths64::new(), FillRule::NonZero);
    let reach = offset(&shadow, radius, EndType::Polygon);
    let polylines = |paths: Paths64| -> Vec<Vec<Point>> {
        paths
            .iter()
            .map(|path| path.iter().copied().map(mm).collect())
            .collect()
    };
    let less = |region: &[Vec<Point>], cut: &Paths64| {
        polylines(difference_64(&rings(region), cut, FillRule::NonZero))
    };
    let more = |region: &[Vec<Point>], add: &Paths64| {
        polylines(union_64(&rings(region), add, FillRule::NonZero))
    };
    Section {
        stock_polylines: section.stock_polylines.clone(),
        removable_polylines: less(&section.removable_polylines, &shadow),
        centre_domain_polylines: less(&section.centre_domain_polylines, &reach),
        wall_offset_polylines: more(&section.wall_offset_polylines, &reach),
        protected_polylines: more(&section.protected_polylines, &shadow),
    }
}

fn scaled(point: Point) -> Point64 {
    Point64::new(
        (point[0] * GRID).round() as i64,
        (point[1] * GRID).round() as i64,
    )
}

fn mm(point: Point64) -> Point {
    [point.x as f64 / GRID, point.y as f64 / GRID]
}

fn ring(points: &[Point]) -> Path64 {
    let mut path: Path64 = points.iter().copied().map(scaled).collect();
    path.dedup();
    if path.first() == path.last() {
        path.pop();
    }
    path
}

fn rings(points: &[Vec<Point>]) -> Paths64 {
    points.iter().map(|points| ring(points)).collect()
}

fn polylines(paths: &Paths64) -> Vec<Vec<Point>> {
    paths
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
        .collect()
}

fn offset(paths: &Paths64, mm: f64, ends: EndType) -> Paths64 {
    inflate_paths_64(paths, mm * GRID, JoinType::Round, ends, 2.0, SAG * GRID)
}

fn sweep(path: &Path64, radius: f64) -> Paths64 {
    if path.first() == path.last() {
        offset(
            &vec![path[..path.len() - 1].to_vec()],
            radius,
            EndType::Joined,
        )
    } else {
        offset(&vec![path.clone()], radius, EndType::Round)
    }
}

// Open exterior targets can be inset from the physical blank. Extend those
// components to their actual open edge so the first band can arrive from air.
fn initial_stock(section: &Section, protected: &Paths64) -> Paths64 {
    let blank = rings(&section.stock_polylines);
    let target = rings(&section.removable_polylines);
    let mut tree = PolyTree64::new();
    boolean_op_tree_64(
        ClipType::Difference,
        FillRule::NonZero,
        &blank,
        protected,
        &mut tree,
    );
    let mut live = target.clone();
    for &index in tree.root().children() {
        let node = &tree.nodes[index];
        let outer = node.polygon();
        let exterior = outer.iter().any(|p| {
            blank
                .iter()
                .any(|ring| point_in_polygon(*p, ring) == PointInPolygonResult::IsOn)
        });
        if !exterior {
            continue;
        }
        let component: Paths64 = std::iter::once(outer.clone())
            .chain(
                node.children()
                    .iter()
                    .map(|&child| tree.nodes[child].polygon().clone()),
            )
            .collect();
        let shared = intersect_64(&component, &target, FillRule::NonZero);
        if area_paths(&shared) > (SAG * GRID).powi(2) {
            live = union_64(&live, &component, FillRule::NonZero);
        }
    }
    union_subjects_64(&live, FillRule::NonZero)
}

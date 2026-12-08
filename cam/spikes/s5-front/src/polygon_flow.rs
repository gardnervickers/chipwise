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
        guided::plan(level)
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

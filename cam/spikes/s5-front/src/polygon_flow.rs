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
        guided::plan(level, None, None)
    }

    fn plan_revisit(
        &self,
        level: &Level,
        in_air: &dyn Fn(Point, Point) -> bool,
    ) -> Result<LevelPlan, String> {
        level.validate(&[])?;
        guided::plan(level, None, Some(in_air))
    }

    fn plan_taper_wall(&self, level: &Level) -> Result<LevelPlan, String> {
        level.validate(&[])?;
        // The full-pocket front's coarse distance field can drop strips that
        // remain only on the wall after a deeper cut. Refine the lattice
        // once for that cleanup. Engagement and audit limits are unchanged.
        guided::plan(level, Some(level.tool_radius / 256.0), None)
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

/// A sampled footprint can run a cell into an area cut by a preceding
/// operation. Only remove a target if it has no resolvable core and the
/// entire border follows cuts recorded at this depth. Width alone cannot
/// distinguish a real thin rib from a sampling fringe. These witnesses
/// affect targeting only. The stock used for collisions is unchanged.
pub(crate) fn prior_cut_fringe(
    target: &mut Vec<Vec<Point>>,
    pitch: f64,
    swept: impl Fn(Point) -> bool,
) {
    let rim = 1.5 * pitch;
    let mut changed = false;
    let mut retained = Vec::new();
    for component in pocket::components(&rings(target)) {
        let thin = offset(&component, -rim, EndType::Polygon).is_empty();
        if thin
            && component
                .iter()
                .all(|ring| follows_cut(ring, pitch, &swept))
        {
            changed = true;
        } else {
            retained.extend(component);
        }
    }
    if changed {
        *target = polylines(&retained);
    }
}

fn follows_cut(path: &Path64, pitch: f64, swept: &impl Fn(Point) -> bool) -> bool {
    let mut overlaps = false;
    for (&a, &b) in path.iter().zip(path.iter().cycle().skip(1)) {
        let [x, y] = mm(a);
        let [u, v] = mm(b);
        let n = ((u - x).hypot(v - y) / pitch).ceil() as usize;
        for step in 0..n {
            let t = step as f64 / n as f64;
            let p = [x + (u - x) * t, y + (v - y) * t];
            if swept(p) {
                overlaps = true;
            } else if ![[1., 0.], [-1., 0.], [0., 1.], [0., -1.]]
                .into_iter()
                .any(|[dx, dy]| swept([p[0] + dx * pitch * 1.5, p[1] + dy * pitch * 1.5]))
            {
                return false;
            }
        }
    }
    overlaps
}

#[test]
fn thin_targets_require_a_nearby_cut_along_the_whole_patch() {
    // A long strip touching earlier motion at only one end, and a rib
    // between two earlier cuts. Neither is a resampling fringe.
    let strip = |a, b| vec![[0., a], [12., a], [12., b], [0., b]];
    let rib = strip(4., 4.18);
    let fringe = strip(9., 9.11);
    let broad = strip(12., 13.);
    let mut targets = vec![rib.clone(), fringe.clone(), broad.clone()];
    prior_cut_fringe(&mut targets, 0.1, |[_, y]| {
        y < 4. || y > 4.18 && y <= 9. || y >= 12.
    });
    assert_eq!(targets.len(), 2);
    assert!(!standing(&targets, std::slice::from_ref(&rib)).is_empty());
    assert!(standing(&targets, std::slice::from_ref(&fringe)).is_empty());
    assert!(!standing(&targets, std::slice::from_ref(&broad)).is_empty());
    let mut strip = vec![rib];
    prior_cut_fringe(&mut strip, 0.1, |[x, _]| x < 5. || x > 7.);
    assert_eq!(strip.len(), 1);
    prior_cut_fringe(&mut strip, 0.1, |_| false);
    assert_eq!(strip.len(), 1);
}

#[test]
fn a_diagonal_fringe_is_measured_in_the_cut_plane() {
    let mut target = vec![vec![[0., 0.], [4., 4.], [3.9, 4.1], [-0.1, 0.1]]];
    prior_cut_fringe(&mut target, 0.1, |[x, y]| y - x < 0.1);
    assert!(target.is_empty());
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

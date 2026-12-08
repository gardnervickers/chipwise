//! Adaptive Wavefront level planning: the guided-front and classic cores, their
//! shared pass submission and residual-stock gaps.

use clipper2_rust::{
    ClipType, EndType, FillRule, JoinType, Path64, Paths64, Point64, PointInPolygonResult,
    PolyTree64, area_paths, boolean_op_tree_64, difference_64, inflate_paths_64, intersect_64,
    point_in_polygon, union_64, union_subjects_64,
};
use std::f64::consts::TAU;

use chipwise_cam::engine::AdaptiveGapReason;

use crate::{
    ClearedColumns, LeadTag, Level, LevelPlanner, MoveKind, PassFamily, PassTag, PathPoint,
    Planned, Point, Section,
    plan::{HelixEntry, LINK_MARGIN, LevelGap},
};

mod arrival_gap;
mod classic;
mod guided;
mod pocket;

pub(crate) use arrival_gap::{missed_arrival_gaps, takes_skipped_load, uncut_gaps};
use pocket::Gap;
const GRID: f64 = 100_000.0;
const SAG: f64 = 0.008;
const WALL_MARGIN: f64 = 4.0 * SAG;

/// Adaptive Wavefront's level planner. `CHIPWISE_CAM_FLOW_CORE=classic`
/// selects Classic Adaptive instead, for benchmarks.
pub struct PolygonFlow;

impl PolygonFlow {
    pub const FLOW_CORE_ENV: &str = "CHIPWISE_CAM_FLOW_CORE";
}

/// Classic Adaptive, the ported FreeCAD planner, whatever the process-wide
/// core setting says.
pub struct ClassicFlow;

impl LevelPlanner for ClassicFlow {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        level.validate(&[])?;
        classic::ClassicPlanner.plan(level, incoming)
    }
}

impl LevelPlanner for PolygonFlow {
    fn plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String> {
        level.validate(&[])?;
        match std::env::var(Self::FLOW_CORE_ENV).as_deref() {
            Ok("guided") | Err(std::env::VarError::NotPresent) => {
                guided::GuidedPlanner.plan(level, incoming)
            }
            Ok("classic") => classic::ClassicPlanner.plan(level, incoming),
            _ => Err("CHIPWISE_CAM_FLOW_CORE must be guided or classic".into()),
        }
    }
}

fn submit(
    plan: Plan,
    level: &Level,
    incoming: &ClearedColumns,
    field: bool,
) -> Result<Planned, String> {
    let at = |[x, y]: Point, z_chart_depth, kind| PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
    };
    let anchor = if let Some(entry) = plan.entries.first().filter(|e| e.before_pass == 0) {
        Some(entry.anchor(level, incoming)?)
    } else {
        plan.passes.first().map(|pass| {
            at(
                pass.points[0],
                incoming.model.blank_max[2] + LINK_MARGIN,
                MoveKind::Rapid,
            )
        })
    };
    let mut points: Vec<_> = anchor.into_iter().collect();
    let mut passes = Vec::with_capacity(plan.passes.len());
    let mut leads = Vec::new();
    let mut pocket_shortcuts = Vec::new();
    for pass in plan.passes {
        let (kind, family) = if pass.wall {
            (MoveKind::WallContour, PassFamily::WallOffset)
        } else if pass.cleanup {
            (MoveKind::Cut, PassFamily::CornerPeel)
        } else {
            (MoveKind::Cut, PassFamily::OffsetRing)
        };
        points.push(at(pass.points[0], level.depth, MoveKind::Link));
        let first_chord = points.len();
        points.extend(pass.points[1..].iter().enumerate().map(|(i, &point)| {
            let is_lead =
                i < pass.approach_chords || i >= pass.points.len() - 1 - pass.departure_chords;
            let kind = if field && is_lead {
                MoveKind::Lead
            } else {
                kind
            };
            at(point, level.depth, kind)
        }));
        let last_chord = points.len() - 1;
        if pass.pocket_shortcut {
            pocket_shortcuts.push(passes.len());
        }
        passes.push(PassTag {
            first_chord,
            last_chord,
            family,
        });
        if pass.approach_chords > 0 {
            leads.push(LeadTag {
                first_chord,
                last_chord: first_chord + pass.approach_chords - 1,
            });
        }
        if pass.departure_chords > 0 {
            leads.push(LeadTag {
                first_chord: last_chord + 1 - pass.departure_chords,
                last_chord,
            });
        }
    }
    let gaps = plan
        .gaps
        .into_iter()
        .map(|gap| LevelGap {
            reason: gap.reason,
            area_mm2: gap.area_mm2,
            rings: gap.polylines,
            depth: level.depth,
        })
        .collect();
    Ok(Planned::from_path(points, passes, leads)
        .with_entries(plan.entries)
        .with_pocket_shortcuts(pocket_shortcuts)
        .with_field_links(field)
        .with_gaps(gaps))
}

struct Pass {
    points: Vec<Point>,
    wall: bool,
    cleanup: bool,
    approach_chords: usize,
    departure_chords: usize,
    pocket_shortcut: bool,
}

struct Plan {
    passes: Vec<Pass>,
    entries: Vec<HelixEntry>,
    gaps: Vec<Gap>,
}

/// `rings`, a region of a level's section, limited to the stock that still
/// stands there. Both are nonzero-filled rings.
pub(crate) fn standing(region: &[Vec<Point>], stock: &[Vec<Point>]) -> Vec<Vec<Point>> {
    intersect_64(&rings(region), &rings(stock), FillRule::NonZero)
        .iter()
        .map(|path| path.iter().copied().map(mm).collect())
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

fn mix(a: Point, b: Point, t: f64) -> Point {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}

fn distance(a: Point, b: Point) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn near_segment(point: Point, a: Point, b: Point) -> f64 {
    let edge = sub(b, a);
    let t = (dot(sub(point, a), edge) / dot(edge, edge)).clamp(0.0, 1.0);
    distance(point, mix(a, b, t))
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

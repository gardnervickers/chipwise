//! Polygon fronts, circular pocket entries and residual stock for experimental adaptive.

use clipper2_rust::{
    ClipType, Clipper64, EndType, FillRule, JoinType, Path64, Paths64, Point64,
    PointInPolygonResult, PolyTree64, area, area_paths, boolean_op_tree_64, difference_64,
    inflate_paths_64, intersect_64, point_in_polygon, ramer_douglas_peucker, simplify_path,
    union_64, union_subjects_64,
};
use rayon::prelude::*;
use std::f64::consts::TAU;

use chipwise_cam::engine::AdaptiveGapReason;

use crate::{
    ClearedColumns, LeadTag, Level, LevelPlanner, MoveKind, PassFamily, PassTag, PathPoint,
    Planned, Point, PostedModel, Section,
    plan::{HelixEntry, LINK_MARGIN, LevelGap},
};

mod arrival_gap;
mod classic;
mod closed;
mod field_core;
mod guided;
mod open_bay;
mod open_exit;
mod pocket;
mod region_index;

pub(crate) use arrival_gap::{missed_arrival_gaps, takes_skipped_load};
use pocket::Gap;
const GRID: f64 = 100_000.0;
const SAG: f64 = 0.008;
const WALL_MARGIN: f64 = 4.0 * SAG;
const WALL_RAIL_MARGIN: f64 = 5.0 * SAG;
const SAMPLE: f64 = 0.40;
const ANGLE_SAMPLES: usize = 72;
const MIN_CHORD: f64 = 0.020;
const CONTACT_ON: usize = 2;
const CONTACT_OFF: usize = 0;

pub struct PolygonFlow;

impl PolygonFlow {
    /// Process-wide setting for the prepared-native closed-pocket planner.
    pub const POCKET_MORPH_ENV: &str = "CHIPWISE_CAM_POCKET_MORPH";
    pub const FLOW_CORE_ENV: &str = "CHIPWISE_CAM_FLOW_CORE";
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PocketMorph {
    H2,
    Blend,
    Harmonic,
}

impl PocketMorph {
    fn configured() -> Result<Self, String> {
        match std::env::var(PolygonFlow::POCKET_MORPH_ENV).as_deref() {
            Ok("h2") => Ok(Self::H2),
            Ok("blend") => Ok(Self::Blend),
            Ok("harmonic") | Err(std::env::VarError::NotPresent) => Ok(Self::Harmonic),
            _ => Err("CHIPWISE_CAM_POCKET_MORPH must be h2, blend or harmonic".into()),
        }
    }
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
            Ok("field" | "offset") => return field_core::FieldPlanner.plan(level, incoming),
            // The guided-front kernel is the new planner.
            Ok("guided") | Err(std::env::VarError::NotPresent) => {
                return guided::GuidedPlanner.plan(level, incoming);
            }
            Ok("classic") => return classic::ClassicPlanner.plan(level, incoming),
            Ok("polygon") => {}
            _ => {
                return Err(
                    "CHIPWISE_CAM_FLOW_CORE must be polygon, field, offset, guided or classic"
                        .into(),
                );
            }
        }
        let plan = plan(level, incoming.model, PocketMorph::configured()?)?;
        submit(plan, level, incoming, false)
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
    air_exit: Option<usize>,
    pocket_shortcut: bool,
}

struct Plan {
    passes: Vec<Pass>,
    entries: Vec<HelixEntry>,
    gaps: Vec<Gap>,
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

fn direction(a: Point, b: Point) -> Point {
    let length = distance(a, b);
    [(b[0] - a[0]) / length, (b[1] - a[1]) / length]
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

fn clip_open(source: &Path64, domain: &Paths64) -> Result<Paths64, String> {
    let mut clipper = Clipper64::new();
    clipper.add_open_subject(&vec![source.clone()]);
    clipper.add_clip(domain);
    let mut pieces = Vec::new();
    if !clipper.execute(
        ClipType::Intersection,
        FillRule::NonZero,
        &mut Vec::new(),
        Some(&mut pieces),
    ) {
        return Err("polygon open-path intersection failed".into());
    }
    // Clipper's open-path result has no winding guarantee. Recover the input
    // heading using a midpoint away from the integer-rounded endpoints.
    for piece in &mut pieces {
        piece.dedup();
        let Some(edge) = piece
            .windows(2)
            .max_by(|a, b| distance(mm(a[0]), mm(a[1])).total_cmp(&distance(mm(b[0]), mm(b[1]))))
        else {
            continue;
        };
        let midpoint = mix(mm(edge[0]), mm(edge[1]), 0.5);
        let nearest = source
            .windows(2)
            .filter(|e| e[0] != e[1])
            .min_by(|a, b| {
                near_segment(midpoint, mm(a[0]), mm(a[1])).total_cmp(&near_segment(
                    midpoint,
                    mm(b[0]),
                    mm(b[1]),
                ))
            })
            .expect("a clipped path has a source edge");
        if dot(
            sub(mm(edge[1]), mm(edge[0])),
            sub(mm(nearest[1]), mm(nearest[0])),
        ) < 0.0
        {
            piece.reverse();
        }
    }
    Ok(pieces)
}

fn cuttable_contours(rings: Paths64, domain: &Paths64) -> Result<Paths64, String> {
    let mut cuts = Vec::new();
    for source in rings {
        let mut source = simplify_path(&source, SAG * GRID / 2.0, true);
        if source.len() < 3 {
            continue;
        }
        // Clipper outer rings are CCW. Reverse all boundaries so the material
        // that generated the offset is on the right, including at holes.
        source.reverse();
        source.push(source[0]);
        let mut pieces = clip_open(&source, domain)?;
        // The artificial seam may separate two otherwise continuous runs.
        if let Some(end) = pieces.iter().position(|p| p.last() == source.first())
            && let Some(start) = pieces.iter().position(|p| p.first() == source.first())
            && end != start
        {
            let tail = pieces.remove(start);
            let end = if end > start { end - 1 } else { end };
            pieces[end].extend(tail.into_iter().skip(1));
        }
        for piece in &mut pieces {
            *piece = simplify_path(piece, SAG * GRID / 2.0, false);
        }
        cuts.extend(pieces);
    }
    Ok(cuts)
}

struct Region(
    Vec<(Path64, [i64; 4], f64)>,
    Option<Vec<region_index::RingIndex>>,
);

impl Region {
    fn new(paths: &Paths64) -> Self {
        Self(
            paths
                .iter()
                .filter(|path| path.len() >= 3)
                .map(|path| {
                    let first = path[0];
                    let mut bounds = [first.x, first.y, first.x, first.y];
                    for p in path {
                        bounds[0] = bounds[0].min(p.x);
                        bounds[1] = bounds[1].min(p.y);
                        bounds[2] = bounds[2].max(p.x);
                        bounds[3] = bounds[3].max(p.y);
                    }
                    (path.clone(), bounds, area(path).signum())
                })
                .collect(),
            None,
        )
    }

    fn indexed(paths: &Paths64) -> Self {
        let mut region = Self::new(paths);
        region.1 = Some(
            region
                .0
                .iter()
                .map(|(ring, bounds, _)| region_index::RingIndex::new(ring, bounds[1], bounds[3]))
                .collect(),
        );
        region
    }

    fn contains(&self, point: Point) -> bool {
        let point = scaled(point);
        let mut winding = 0.0;
        for (i, (path, [x0, y0, x1, y1], sign)) in self.0.iter().enumerate() {
            if point.x < *x0 || point.x > *x1 || point.y < *y0 || point.y > *y1 {
                continue;
            }
            let hit = self.1.as_ref().map_or_else(
                || point_in_polygon(point, path),
                |indices| indices[i].locate(point),
            );
            match hit {
                PointInPolygonResult::IsOn => return true,
                PointInPolygonResult::IsInside => winding += sign,
                PointInPolygonResult::IsOutside => {}
            }
        }
        winding != 0.0
    }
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

fn sampled(path: &Path64) -> Path64 {
    let mut result = vec![path[0]];
    for edge in path.windows(2) {
        let (a, b) = (mm(edge[0]), mm(edge[1]));
        let count = (distance(a, b) / SAMPLE).ceil() as usize;
        result.extend((1..=count).map(|index| scaled(mix(a, b, index as f64 / count as f64))));
    }
    result
}

fn remove_short_chords(path: &mut Path64) {
    remove_chords_below(path, MIN_CHORD);
}

fn remove_chords_below(path: &mut Path64, minimum: f64) {
    let mut write = 1;
    for read in 1..path.len() {
        if distance(mm(path[write - 1]), mm(path[read])) >= minimum {
            path[write] = path[read];
            write += 1;
        } else if read + 1 == path.len()
            && write > 1
            && distance(mm(path[write - 2]), mm(path[read])) >= minimum
        {
            path[write - 1] = path[read];
        }
    }
    path.truncate(write);
}

fn retreat_floor_exit(path: &mut Path64, posted: PostedModel, radius: f64) -> Option<Point> {
    loop {
        let &[previous, last] = path.last_chunk::<2>()?;
        let exit = posted.floor_exit(mm(previous), mm(last), radius);
        if scaled(exit) != previous {
            *path.last_mut().unwrap() = scaled(exit);
            return Some(exit);
        }
        path.pop();
    }
}

#[derive(Default)]
struct Contact {
    right: usize,
    left: usize,
}

impl Contact {
    fn total(&self) -> usize {
        self.right + self.left
    }
}

fn contact(live: &Region, directions: &[Point], p: Point, tangent: Point, radius: f64) -> Contact {
    let left = [-tangent[1], tangent[0]];
    let mut result = Contact::default();
    for &[x, y] in directions {
        let u = [x * tangent[0] + y * left[0], x * tangent[1] + y * left[1]];
        let q = [p[0] + radius * u[0], p[1] + radius * u[1]];
        if live.contains(q) {
            if y < 0.0 {
                result.right += 1;
            } else {
                result.left += 1;
            }
        }
    }
    result
}

fn edge_contact(live: &Region, directions: &[Point], edge: &[Point64], radius: f64) -> Contact {
    let (a, b) = (mm(edge[0]), mm(edge[1]));
    contact(live, directions, mix(a, b, 0.5), direction(a, b), radius)
}

fn turn_contacts(
    live: &Region,
    directions: &[Point],
    edge: &[Point64],
    radius: f64,
) -> impl Iterator<Item = Contact> {
    let (a, b) = (mm(edge[0]), mm(edge[1]));
    let heading = direction(a, b);
    [0.0, 0.25, 0.50, 0.75, 1.0].into_iter().flat_map(move |t| {
        [radius, radius + 2.0 * SAG].map(|r| contact(live, directions, mix(a, b, t), heading, r))
    })
}

fn active_stretches(path: &Path64, live: &Region, directions: &[Point], radius: f64) -> Paths64 {
    let mut path = path.clone();
    let mut counts: Vec<_> = path
        .windows(2)
        .map(|edge| edge_contact(live, directions, edge, radius).total())
        .collect();
    // Put the seam of a cyclic contour in air so an active run crossing
    // the former seam is emitted once.
    if path.first() == path.last()
        && let Some(seam) = counts.iter().position(|&count| count <= CONTACT_OFF)
    {
        path.pop();
        path.rotate_left(seam);
        path.push(path[0]);
        counts.rotate_left(seam);
    }

    let mut result = Vec::new();
    let mut start = None;
    let mut last = 0;
    let mut gap = 0.0;
    let overlap = radius / 8.0;
    for (index, &count) in counts.iter().enumerate() {
        if count
            > if start.is_some() {
                CONTACT_OFF
            } else {
                CONTACT_ON
            }
        {
            start.get_or_insert(index);
            last = index + 1;
            gap = 0.0;
        } else if let Some(first) = start {
            gap += distance(mm(path[index]), mm(path[index + 1]));
            if gap > overlap {
                result.push(path[first..=last].to_vec());
                start = None;
            }
        }
    }
    if let Some(first) = start {
        result.push(path[first..=last].to_vec());
    }
    result
}

fn shifted(point: Point, heading: Point, retreat: f64) -> Point {
    [
        point[0] - heading[1] * retreat,
        point[1] + heading[0] * retreat,
    ]
}

// Neighbouring stations can move along different normals and exchange their
// order. Bypass a tiny fold only with a legal, bounded climb chord.
fn remove_easing_folds(
    path: &mut Path64,
    domain: &Paths64,
    live: &Region,
    directions: &[Point],
    radius: f64,
    limit: f64,
) {
    let mut ordered = Vec::with_capacity(path.len());
    for endpoint in path.drain(..) {
        if let &[.., a, b, c] = ordered.as_slice() {
            let [pa, pb, pc, pd] = [a, b, c, endpoint].map(mm);
            let reverse = sub(pc, pb);
            if a != endpoint
                && b != endpoint
                && distance(pb, pc) < SAMPLE / 4.0
                && dot(sub(pb, pa), reverse) < 0.0
                && dot(reverse, sub(pd, pc)) < 0.0
                && near_segment(pc, pa, pd) <= WALL_MARGIN
            {
                let chord = vec![b, endpoint];
                if clip_open(&chord, domain)
                    .is_ok_and(|pieces| pieces.len() == 1 && pieces[0] == chord)
                    && turn_contacts(live, directions, &chord, radius)
                        .all(|c| c.left <= c.right && c.total() as f64 <= limit)
                {
                    ordered.pop();
                }
            }
        }
        ordered.push(endpoint);
    }
    *path = ordered;
}

fn ease_rough_front(
    mut path: Path64,
    live: &Region,
    domain_paths: &Paths64,
    directions: &[Point],
    radius: f64,
    aim: f64,
) -> Path64 {
    let domain = Region::indexed(domain_paths);
    let aim = aim * directions.len() as f64 / (TAU / 2.0);
    let closed = path.first() == path.last();
    for _ in 0..4 {
        let mut lengths = vec![0.0];
        for edge in path.windows(2) {
            lengths.push(lengths.last().unwrap() + distance(mm(edge[0]), mm(edge[1])));
        }
        let total = *lengths.last().unwrap();
        let mut retreat = vec![0.0_f64; path.len()];
        for (index, edge) in path.windows(2).enumerate() {
            let (a, b) = (mm(edge[0]), mm(edge[1]));
            let heading = direction(a, b);
            let load = |amount| {
                [0.0, 0.5, 1.0]
                    .into_iter()
                    .map(|t| {
                        contact(
                            live,
                            directions,
                            shifted(mix(a, b, t), heading, amount),
                            heading,
                            radius,
                        )
                        .total()
                    })
                    .max()
                    .unwrap_or(0) as f64
            };
            if load(0.0) <= 1.17 * aim {
                continue;
            }
            let mut lo = 0.0;
            let mut hi = radius / 2.0;
            while hi - lo > SAG {
                let mid = (lo + hi) / 2.0;
                if load(mid) <= aim {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let station = mix([lengths[index], 0.0], [lengths[index + 1], 0.0], 0.5)[0];
            let span = radius.max(hi * 8.0);
            for (i, &length) in lengths.iter().enumerate() {
                let mut delta = (length - station).abs();
                if closed {
                    delta = delta.min(total - delta);
                }
                if delta < span {
                    let weight = (1.0 + (delta / span * TAU / 2.0).cos()) / 2.0;
                    retreat[i] = retreat[i].max(hi * weight);
                }
            }
        }
        if retreat.iter().all(|&amount| amount < SAG) {
            break;
        }
        let mut eased = path.clone();
        for (index, &amount) in retreat.iter().enumerate() {
            if amount < SAG {
                continue;
            }
            let before = if closed && index == 0 {
                path.len() - 2
            } else {
                index.saturating_sub(1)
            };
            let after = if closed && index == path.len() - 1 {
                1
            } else {
                (index + 1).min(path.len() - 1)
            };
            if path[before] == path[after] {
                continue;
            }
            let p = mm(path[index]);
            let q = shifted(p, direction(mm(path[before]), mm(path[after])), amount);
            if domain.contains(q) {
                eased[index] = scaled(q);
            }
        }
        remove_easing_folds(
            &mut eased,
            domain_paths,
            live,
            directions,
            radius,
            1.25 * aim,
        );
        remove_short_chords(&mut eased);
        if eased.len() < 2 {
            break;
        }
        path = eased;
    }
    path
}

fn tangent_arc(p: Point, tangent: Point, size: f64, lead_in: bool) -> Path64 {
    let left = [-tangent[1], tangent[0]];
    let max_angle = TAU / 4.0;
    let chord_angle = 2.0 * (1.0 - SAG / size).acos();
    let steps = (max_angle / chord_angle).ceil().max(2.0) as usize;
    let mut result: Path64 = (0..=steps)
        .map(|i| {
            let angle = max_angle * i as f64 / steps as f64;
            let along = if lead_in { -1.0 } else { 1.0 } * size * angle.sin();
            let away = size * (1.0 - angle.cos());
            scaled([
                p[0] + tangent[0] * along + left[0] * away,
                p[1] + tangent[1] * along + left[1] * away,
            ])
        })
        .collect();
    if lead_in {
        result.reverse();
    }
    result
}

fn lead(
    path: &[Point64],
    domain: &Region,
    live: &Region,
    blocked: &Region,
    directions: &[Point],
    radius: f64,
    limit: usize,
    lead_in: bool,
) -> Option<Path64> {
    let edge = if lead_in {
        &path[..2]
    } else {
        &path[path.len() - 2..]
    };
    let at = if lead_in { mm(edge[0]) } else { mm(edge[1]) };
    let tangent = direction(mm(edge[0]), mm(edge[1]));
    if !blocked.contains(at) {
        return Some(Vec::new());
    }
    [0.45, 0.65, 0.90, 1.20]
        .into_iter()
        .map(|scale| tangent_arc(at, tangent, radius * scale, lead_in))
        .find(|arc| {
            let endpoint = if lead_in {
                arc[0]
            } else {
                *arc.last().unwrap()
            };
            !blocked.contains(mm(endpoint))
                && arc.iter().all(|&p| domain.contains(mm(p)))
                && arc.windows(2).all(|edge| {
                    let c = edge_contact(live, directions, edge, radius);
                    c.left <= c.right && c.total() <= limit
                })
        })
}

fn tapered_turn(pivot: Point, tangent: Point, width: f64, setback: f64, shape: f64) -> Path64 {
    // The quartic bend tapers away from the stock. The straight clearance
    // extensions follow its end chords.
    let steps = (2.0 * (width + setback) / (SAMPLE / 2.0)).ceil().max(8.0) as usize;
    (0..=steps)
        .map(|i| {
            let t = i as f64 * 2.0 / steps as f64 - 1.0;
            let across = t * t;
            let p = shifted(pivot, tangent, setback * across * (1.0 + across) / 2.0);
            let along = width * t * (1.0 + shape * (1.0 - across));
            scaled([p[0] + along * tangent[0], p[1] + along * tangent[1]])
        })
        .collect()
}

fn extend_to_clear(
    mut arc: Path64,
    domain: &Region,
    blocked: &Region,
    radius: f64,
) -> Option<Path64> {
    let extend = |a: Point64, b: Point64| {
        let start = mm(a);
        let heading = direction(mm(b), start);
        let steps = (radius / SAMPLE).ceil() as usize;
        for i in 0..=steps {
            let point = [
                start[0] + heading[0] * i as f64 * SAMPLE,
                start[1] + heading[1] * i as f64 * SAMPLE,
            ];
            if !domain.contains(point) {
                return None;
            }
            if !blocked.contains(point) {
                return Some(scaled(point));
            }
        }
        None
    };
    let start = extend(arc[0], arc[1])?;
    let end = extend(arc[arc.len() - 1], arc[arc.len() - 2])?;
    if start != arc[0] {
        arc.insert(0, start);
    }
    if end != *arc.last().unwrap() {
        arc.push(end);
    }
    Some(arc)
}

fn peak_load(paths: &Paths64, live: &Region, directions: &[Point], radius: f64) -> usize {
    paths
        .iter()
        .filter(|path| path.len() >= 2)
        .filter_map(|path| {
            let mut probe = sampled(path);
            remove_short_chords(&mut probe);
            probe
                .windows(2)
                .flat_map(|edge| turn_contacts(live, directions, edge, radius))
                .map(|contact| contact.total())
                .max()
        })
        .max()
        .unwrap_or(0)
}

struct Flow<'a> {
    level: &'a Level,
    posted: PostedModel,
    domain: Paths64,
    live: Paths64,
    directions: Vec<Point>,
    passes: Vec<Pass>,
}

impl Flow<'_> {
    fn add(&mut self, path: Path64, wall: bool) {
        if path.len() < 2 {
            return;
        }
        let radius = self.level.tool_radius;
        let limit = (1.20 * self.level.max_engagement_rad * self.directions.len() as f64
            / (TAU / 2.0)) as usize;
        let live = Region::indexed(&self.live);
        let domain = Region::indexed(&self.domain);
        let mut path = sampled(&path);
        remove_short_chords(&mut path);
        if path.len() < 2 {
            return;
        }
        if !wall {
            path = ease_rough_front(
                path,
                &live,
                &self.domain,
                &self.directions,
                radius,
                self.level.max_engagement_rad,
            );
        }
        let stretches = active_stretches(&path, &live, &self.directions, radius);
        let blank = Region::indexed(&rings(&self.level.section.stock_polylines));
        for mut stretch in stretches {
            let live = Region::indexed(&self.live);
            let blocked =
                Region::indexed(&offset(&self.live, radius + WALL_MARGIN, EndType::Polygon));
            let side = stretch.windows(2).fold(0.0, |side, edge| {
                let c = edge_contact(&live, &self.directions, edge, radius);
                side + (c.right as f64 - c.left as f64) * distance(mm(edge[0]), mm(edge[1]))
            });
            if side < 0.0 {
                stretch.reverse();
            }
            if !wall {
                let aim = self.level.max_engagement_rad;
                let step = self.level.stepover.min(radius * (1.0 - aim.cos()));
                let trimmed = open_bay::trim_close_ends(stretch.clone(), self, step);
                // A converging start may be in stock. Retain the original
                // approach if the trimmed start has no bounded climb lead.
                if trimmed.len() < 2
                    || trimmed.first() == stretch.first()
                    || lead(
                        &trimmed,
                        &domain,
                        &live,
                        &blocked,
                        &self.directions,
                        radius,
                        limit,
                        true,
                    )
                    .is_some()
                {
                    stretch = trimmed;
                }
            }
            if stretch.len() < 2 {
                continue;
            }
            let mut approach_len = 0;
            if stretch.first() == stretch.last() {
                let mut indices: Vec<_> = (0..stretch.len() - 1).collect();
                indices.sort_by_key(|&index| {
                    edge_contact(&live, &self.directions, &stretch[index..=index + 1], radius)
                        .total()
                });
                if let Some((index, approach)) = indices.into_iter().find_map(|index| {
                    lead(
                        &stretch[index..=index + 1],
                        &domain,
                        &live,
                        &blocked,
                        &self.directions,
                        radius,
                        limit,
                        true,
                    )
                    .map(|approach| (index, approach))
                }) {
                    stretch.pop();
                    stretch.rotate_left(index);
                    stretch.push(stretch[0]);
                    if !approach.is_empty() {
                        approach_len = approach.len();
                        stretch.splice(..1, approach);
                    }
                }
            } else if let Some(approach) = lead(
                &stretch,
                &domain,
                &live,
                &blocked,
                &self.directions,
                radius,
                limit,
                true,
            ) && !approach.is_empty()
            {
                approach_len = approach.len();
                stretch.splice(..1, approach);
            }
            let departure = lead(
                &stretch,
                &domain,
                &live,
                &blocked,
                &self.directions,
                radius,
                limit,
                false,
            )
            .unwrap_or_default();
            stretch.extend(departure.iter().copied().skip(1));
            let previous = self
                .passes
                .last()
                .is_some_and(|pass| pass.air_exit.is_some());
            let before = (previous || departure.len() >= 3).then(|| self.live.clone());
            if self.commit_with_leads(stretch, wall, false, approach_len, departure.len())
                && let Some(before) = before
            {
                let (current, prior) = self.passes.split_last_mut().unwrap();
                if let Some(prior) = prior.last_mut() {
                    open_exit::pair(
                        prior,
                        current.points[0],
                        &before,
                        &self.domain,
                        &blank,
                        radius,
                    );
                }
                current.air_exit =
                    open_exit::air_exit(current, &departure, &blank, &before, radius);
            }
        }
    }

    fn commit_pass(&mut self, path: Path64, wall: bool, cleanup: bool) -> bool {
        self.commit_with_leads(path, wall, cleanup, 0, 0)
    }

    fn commit_with_leads(
        &mut self,
        source: Path64,
        wall: bool,
        cleanup: bool,
        approach_len: usize,
        departure_len: usize,
    ) -> bool {
        let mut path = ramer_douglas_peucker(&source, MIN_CHORD * GRID / 20.0);
        remove_short_chords(&mut path);
        self.commit_polyline(path, &source, wall, cleanup, approach_len, departure_len)
    }

    fn commit_polyline(
        &mut self,
        mut path: Path64,
        source: &[Point64],
        wall: bool,
        cleanup: bool,
        approach_len: usize,
        departure_len: usize,
    ) -> bool {
        let radius = self.level.tool_radius;
        let Some(exit) = retreat_floor_exit(&mut path, self.posted, radius) else {
            return false;
        };
        let remaining = difference_64(&self.live, &sweep(&path, radius), FillRule::NonZero);
        if area_paths(&self.live) - area_paths(&remaining) < (SAG * GRID).powi(2) {
            return false;
        }
        let approach = &source[..approach_len];
        let departure = &source[source.len() - departure_len.saturating_sub(1)..];
        let approach_chords = path
            .iter()
            .skip(1)
            .take_while(|point| approach.contains(point))
            .count();
        let departure_chords = path[1..]
            .iter()
            .rev()
            .take_while(|point| departure.contains(point))
            .count();
        let mut points: Vec<_> = path.into_iter().map(mm).collect();
        *points.last_mut().unwrap() = exit;
        self.passes.push(Pass {
            points,
            wall,
            cleanup,
            approach_chords,
            departure_chords,
            air_exit: None,
            pocket_shortcut: false,
        });
        self.live = remaining;
        true
    }

    fn finish_wall(
        &mut self,
        wall: &Paths64,
        protected: &Paths64,
        step: f64,
    ) -> Result<usize, String> {
        let radius = self.level.tool_radius;
        let aim = self.level.max_engagement_rad;
        let limit = 1.23 * aim * self.directions.len() as f64 / (TAU / 2.0);
        let rail = cuttable_contours(wall.clone(), &self.domain)?;
        let samples: Vec<_> = rail
            .iter()
            .filter(|path| path.len() >= 2)
            .map(|path| {
                let mut path = sampled(path);
                remove_short_chords(&mut path);
                path
            })
            .collect();
        let domain = Region::indexed(&self.domain);

        // Relieve a tight turn from a cleared approach. The rail on both
        // sides of peak load sets the tangent and the direction of advance.
        for _ in 0..24 {
            let live = Region::indexed(&self.live);
            let worst = samples
                .iter()
                .filter_map(|path| {
                    let (index, load) = path
                        .windows(2)
                        .enumerate()
                        .map(|(index, edge)| {
                            (
                                index,
                                edge_contact(&live, &self.directions, edge, radius).total(),
                            )
                        })
                        .max_by_key(|&(_, load)| load)?;
                    Some((path, index, load))
                })
                .max_by_key(|&(_, _, load)| load);
            let Some((path, index, load)) = worst else {
                break;
            };
            if load as f64 <= limit {
                break;
            }
            let witness = mix(mm(path[index]), mm(path[index + 1]), 0.5);
            let mut start = index;
            let mut end = index + 1;
            while start > 0 && distance(mm(path[start]), witness) < radius / 3.0 {
                start -= 1;
            }
            while end + 1 < path.len() && distance(mm(path[end]), witness) < radius / 3.0 {
                end += 1;
            }
            let tangent = direction(mm(path[start]), mm(path[end]));
            let right = [tangent[1], -tangent[0]];
            let pivot = path[start..=end]
                .iter()
                .copied()
                .map(mm)
                .max_by(|&a, &b| dot(a, right).total_cmp(&dot(b, right)))
                .unwrap();
            let blocked =
                Region::indexed(&offset(&self.live, radius + WALL_MARGIN, EndType::Polygon));
            let mut best = None;
            let mut best_removal = 0.0;
            for scale in [0.05, 0.10, 0.18, 0.30, 0.45, 0.68, 1.0] {
                for (setback, shape) in [
                    (0.3, 0.0),
                    (0.55, 0.0),
                    (0.75, 0.15),
                    (1.0, 0.3),
                    (1.2, 0.45),
                    (1.6, 0.60),
                    (2.0, 0.75),
                ] {
                    let mut closest = MIN_CHORD;
                    let mut farthest = radius;
                    let mut relief = None;
                    while farthest - closest > 2.0 * SAG {
                        let reserve = (closest + farthest) / 2.0;
                        let curve = tapered_turn(
                            shifted(pivot, tangent, reserve),
                            tangent,
                            radius * scale,
                            radius * scale * setback,
                            shape,
                        );
                        let mut peak = 0;
                        let trial = extend_to_clear(curve, &domain, &blocked, radius);
                        if let Some(curve) = trial.filter(|curve| {
                            curve.iter().all(|&point| domain.contains(mm(point)))
                                && sampled(curve).windows(2).all(|edge| {
                                    turn_contacts(&live, &self.directions, edge, radius).all(|c| {
                                        peak = peak.max(c.total());
                                        c.right >= c.left && c.total() as f64 <= limit - 2.0
                                    })
                                })
                        }) {
                            farthest = reserve;
                            if peak > CONTACT_ON {
                                relief = Some(curve);
                            }
                        } else {
                            closest = reserve;
                        }
                    }
                    if let Some(curve) = relief {
                        let removed =
                            intersect_64(&self.live, &sweep(&curve, radius), FillRule::NonZero);
                        let area = area_paths(&removed);
                        if area > best_removal {
                            best_removal = area;
                            best = Some(curve);
                        }
                    }
                }
            }
            let Some(curve) = best else { break };
            if best_removal < (step / 8.0) * radius * GRID.powi(2) {
                break;
            }
            if !self.commit_pass(curve, false, true) {
                break;
            }
        }
        let live = Region::indexed(&self.live);
        let limit = 1.245 * aim * self.directions.len() as f64 / (TAU / 2.0);
        let mut finish = rail;
        let mut best_peak = peak_load(&finish, &live, &self.directions, radius);
        if best_peak as f64 > limit {
            let mut lo = 0.0;
            let mut hi = radius / 5.0;
            while hi - lo > SAG {
                let mid = (lo + hi) / 2.0;
                let round = offset(&offset(wall, mid, EndType::Polygon), -mid, EndType::Polygon);
                let envelope = union_64(wall, &round, FillRule::NonZero);
                let candidate = cuttable_contours(envelope, &self.domain)?;
                let load = peak_load(&candidate, &live, &self.directions, radius);
                if load as f64 <= limit {
                    hi = mid;
                    finish = candidate;
                    best_peak = load;
                } else {
                    lo = mid;
                    if best_peak as f64 > limit && load < best_peak {
                        finish = candidate;
                        best_peak = load;
                    }
                }
            }
        }
        if best_peak as f64 > 1.25 * aim * self.directions.len() as f64 / (TAU / 2.0) + 1.0
            && let Some(position) = self
                .passes
                .last()
                .and_then(|pass| pass.points.last())
                .copied()
        {
            // A rounded rail could slot where two walls approach. Advance
            // bounded offsets from the already-cleared shoulders.
            let support = offset(&self.domain, radius + step, EndType::Polygon);
            let solid = union_64(&self.live, protected, FillRule::NonZero);
            let cleared = difference_64(&support, &solid, FillRule::NonZero);
            return pocket::grow_open_wall(self, cleared, scaled(position), step);
        }
        for cut in finish {
            self.add(cut, true);
        }
        Ok(0)
    }
}

struct Band {
    front: Paths64,
    wall: bool,
}

fn next_band(solid: &Paths64, wall: &Paths64, radius: f64, step: f64) -> Band {
    let front = |advance| offset(solid, radius - advance, EndType::Polygon);
    if wall.is_empty() {
        return Band {
            front: front(step),
            wall: false,
        };
    }

    let max_last = 1.25 * step;
    let min_strip = radius / 4.0;
    let fits = |advance| {
        let outside = difference_64(&front(advance), wall, FillRule::NonZero);
        area_paths(&outside) <= (SAG * GRID).powi(2)
    };
    // Look ahead a band so an even split can move the preceding pass when
    // splitting only the last nominal remainder would create a thin strip.
    let (last, ahead) = rayon::join(|| fits(max_last), || fits(3.0 * max_last));
    if last {
        return Band {
            front: Vec::new(),
            wall: true,
        };
    }
    if ahead {
        let hi = smallest_fit(max_last, 3.0 * max_last, &fits);
        let count = (hi / max_last).ceil();
        let width = hi / count;
        if width >= min_strip {
            return Band {
                front: front(width),
                wall: false,
            };
        }
    }
    Band {
        front: front(step),
        wall: false,
    }
}

/// Bisect to within SAG for the smallest advance that fits. Evaluates the
/// next few bisection steps in parallel; the midpoints and the result match a
/// serial bisection for any thread count.
fn smallest_fit(mut lo: f64, mut hi: f64, fits: &(impl Fn(f64) -> bool + Sync)) -> f64 {
    const STEPS: usize = 3;
    while hi - lo > SAG {
        // Bisection tree in heap order: node i continues to 2i + 1 when its
        // midpoint fits and to 2i + 2 when it does not.
        let mut nodes = vec![(lo, hi)];
        for i in 0..(1 << STEPS) - 1 {
            let (a, b) = nodes[i];
            let mid = (a + b) / 2.0;
            nodes.extend([(a, mid), (mid, b)]);
        }
        let fit: Vec<_> = nodes[..(1 << STEPS) - 1]
            .par_iter()
            .map(|&(a, b)| b - a > SAG && fits((a + b) / 2.0))
            .collect();
        let mut i = 0;
        for _ in 0..STEPS {
            let (a, b) = nodes[i];
            if b - a <= SAG {
                break;
            }
            i = if fit[i] { 2 * i + 1 } else { 2 * i + 2 };
        }
        (lo, hi) = nodes[i];
    }
    hi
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

fn plan(level: &Level, posted: PostedModel, morph: PocketMorph) -> Result<Plan, String> {
    let radius = level.tool_radius;
    let aim = level.max_engagement_rad;
    let step = level.stepover.min(radius * (1.0 - aim.cos()));
    if !radius.is_finite() || !aim.is_finite() || !(0.0..TAU / 2.0).contains(&aim) || step <= SAG {
        return Err("invalid radius, stepover or engagement".into());
    }
    let section = &level.section;
    let domain = offset(
        &rings(&section.centre_domain_polylines),
        -WALL_MARGIN,
        EndType::Polygon,
    );
    let protected = union_subjects_64(&rings(&section.protected_polylines), FillRule::NonZero);
    let mut flow = Flow {
        level,
        posted,
        domain,
        live: initial_stock(section, &protected),
        directions: (0..ANGLE_SAMPLES)
            .map(|i| {
                let angle = ((i as f64 + 0.5) / ANGLE_SAMPLES as f64 - 0.5) * TAU / 2.0;
                [angle.cos(), angle.sin()]
            })
            .collect(),
        passes: Vec::new(),
    };

    // The inaccessible solid remains in the front geometry even after
    // neighbouring removable stock has been swept.
    let wall = offset(
        &rings(&section.wall_offset_polylines),
        WALL_RAIL_MARGIN,
        EndType::Polygon,
    );
    let rough_wall = offset(&wall, radius / 4.0, EndType::Polygon);
    let blank = rings(&section.stock_polylines);
    let (open, pockets) = pocket::divide(&flow.domain, &blank, radius);
    let mut gaps = pocket::unreachable(section, radius, &flow.domain);
    let mut entries = Vec::new();
    let reach = offset(&flow.domain, radius, EndType::Polygon);
    flow.domain = open;
    flow.run_bands(&protected, &wall, &rough_wall, step)?;
    let open_reach = offset(&flow.domain, radius, EndType::Polygon);
    let open_rest = intersect_64(&flow.live, &open_reach, FillRule::NonZero);
    if area_paths(&open_rest) > radius * SAG * GRID.powi(2) {
        gaps.push(Gap::new(AdaptiveGapReason::BoundedOpenFront, &open_rest));
    }
    for component in pockets {
        flow.domain = component;
        let reach = offset(&flow.domain, radius, EndType::Polygon);
        if area_paths(&intersect_64(&flow.live, &reach, FillRule::NonZero)) < (SAG * GRID).powi(2) {
            continue;
        }
        closed::plan(&mut flow, &reach, step, morph, &mut entries, &mut gaps)?;
    }
    gaps.extend(pocket::clearance_margin(
        section, &flow.live, &reach, radius,
    ));
    Ok(Plan {
        passes: flow.passes,
        entries,
        gaps,
    })
}

impl Flow<'_> {
    fn run_bands(
        &mut self,
        protected: &Paths64,
        wall: &Paths64,
        rough_wall: &Paths64,
        step: f64,
    ) -> Result<usize, String> {
        if self.domain.is_empty() {
            return Ok(0);
        }
        let radius = self.level.tool_radius;
        let mut bands = 0;
        loop {
            let solid = union_64(&self.live, protected, FillRule::NonZero);
            let band = next_band(&solid, wall, radius, step);
            if band.wall {
                break;
            }
            let envelope = union_64(&band.front, rough_wall, FillRule::NonZero);
            // Closing the envelope rounds re-entrant joins on the cleared side.
            let round = offset(
                &offset(&envelope, radius, EndType::Polygon),
                -radius,
                EndType::Polygon,
            );
            let frontier = union_64(&envelope, &round, FillRule::NonZero);
            let before = self.passes.len();
            let mut contours = cuttable_contours(frontier, &self.domain)?;
            while !contours.is_empty() {
                let at = self
                    .passes
                    .last()
                    .and_then(|pass| pass.points.last())
                    .copied();
                let cut = open_bay::next_contour(
                    &mut contours,
                    at,
                    &Region::indexed(&self.live),
                    &self.directions,
                    radius,
                );
                self.add(cut, false);
            }
            if self.passes.len() == before {
                break;
            }
            bands += 1;
            if bands == 256 {
                return Err("flow reached the band limit without exhausting the open front".into());
            }
        }
        Ok(bands + self.finish_wall(wall, protected, step)?)
    }
}

//! Geometry of a roughing level and the stock left by its cuts.

use clipper2_rust::{
    ClipType, Clipper64, ClipperOffset, EndType, FillRule, JoinType, Path64, Paths64, Point64,
    PointInPolygonResult, PolyTree64, area_paths, boolean_op_tree_64, difference_64,
    inflate_paths_64, intersect_64, point_in_polygon, union_64, union_subjects_64,
};

use chipwise_cam::engine::AdaptiveGapReason;

use crate::section::{HelixEntry, Level, LevelGap, LevelPlan, Point, Section};

mod arrival_gap;
mod plan;
mod pocket;

pub(crate) use arrival_gap::uncut_gaps;
pub(crate) use plan::{plan, plan_from};
const GRID: f64 = 100_000.0;
const SAG: f64 = 0.008;
const WALL_MARGIN: f64 = 4.0 * SAG;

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
        let n = (chipwise_trig::hypot(u - x, v - y) / pitch).ceil() as usize;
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

/// Bound the offsetter's work on long, tightly folded cuts. Only the
/// area used to report gaps is partitioned. The judge sees the original
/// uninterrupted motion. Short cuts keep the original offset exactly.
fn continuous_sweep(
    mut path: Path64,
    radius: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Paths64, String> {
    const LEAF_POINTS: usize = 32;
    // Short strokes do not amortise the extra unions. Keep them unchanged.
    if path.len() <= 4 * LEAF_POINTS {
        return Ok(sweep(&path, radius));
    }
    path.dedup();
    if path.len() <= LEAF_POINTS {
        return Ok(sweep(&path, radius));
    }
    let open = path.first() != path.last();
    if !open {
        // Include the join at the first vertex in the last piece.
        path.push(path[1]);
    }

    fn span(
        points: &[Point64],
        radius: f64,
        start_cap: bool,
        end_cap: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Paths64, String> {
        if cancelled() {
            return Err("Roughing level cancelled".into());
        }
        if points.len() <= LEAF_POINTS {
            // Clipper applies both caps together. At a real endpoint keep
            // its round cap. Any extra internal cap lies in the same cutter
            // disc, approximated at the same SAG as the original joins.
            let ends = if start_cap || end_cap {
                EndType::Round
            } else {
                EndType::Butt
            };
            return Ok(offset(&vec![points.to_vec()], radius, ends));
        }
        // Overlap a complete chord so that both edges of every corner
        // occur in one offset. Pairwise union discards interior edges
        // before the next merge, without simplifying the surviving ones.
        let middle = points.len() / 2;
        let a = span(&points[..=middle], radius, start_cap, false, cancelled)?;
        let b = span(&points[middle - 1..], radius, false, end_cap, cancelled)?;
        Ok(union_64(&a, &b, FillRule::NonZero))
    }
    span(&path, radius, open, open, cancelled)
}

fn axial_offset(paths: &Paths64, amount: f64, ends: EndType) -> Result<Paths64, String> {
    let mut offset = ClipperOffset::new(2., SAG * GRID, false, false);
    offset.add_paths(paths, JoinType::Round, ends);
    let mut result = Paths64::new();
    offset.execute(amount * GRID, &mut result);
    if offset.error_code() == 0 {
        Ok(result)
    } else {
        Err("Roughing axial stock offset failed".into())
    }
}

fn axial_boolean(op: ClipType, subject: &Paths64, clip: &Paths64) -> Result<Paths64, String> {
    let mut kernel = Clipper64::new();
    kernel.add_subject(subject);
    kernel.add_clip(clip);
    let mut result = Paths64::new();
    if kernel.execute(op, FillRule::NonZero, &mut result, None) {
        Ok(result)
    } else {
        Err("Roughing axial stock polygon operation failed".into())
    }
}

/// The part of an upper stock envelope the accepted cut chords have
/// not cleared. Every chord supplied here spans the full axial band.
pub(crate) fn uncut_upper_stock(
    bounds: chipwise_geom::Aabb2,
    chords: impl IntoIterator<Item = [Point; 2]>,
    radius: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Vec<Point>>, String> {
    let mut runs = Paths64::new();
    let mut path = Path64::new();
    for [a, b] in chords {
        if cancelled() {
            return Err("Roughing level cancelled".into());
        }
        let [a, b] = [scaled(a), scaled(b)];
        if a == b {
            continue;
        }
        if path.last() != Some(&a) {
            if !path.is_empty() {
                runs.push(std::mem::take(&mut path));
            }
            path.push(a);
        }
        path.push(b);
    }
    if !path.is_empty() {
        runs.push(path);
    }
    let swept = if runs.is_empty() {
        Paths64::new()
    } else {
        axial_offset(&runs, radius, EndType::Round)?
    };
    let (lo, hi) = (bounds.min, bounds.max);
    let stock = vec![ring(&[
        [lo.x, lo.y],
        [hi.x, lo.y],
        [hi.x, hi.y],
        [lo.x, hi.y],
    ])];
    Ok(polylines(&axial_boolean(
        ClipType::Difference,
        &stock,
        &swept,
    )?))
}

/// Constrain the cutter centres using the live upper band. Reject a
/// changed order if this would leave reachable target past its tolerance.
pub(crate) fn restrict_upper_stock(
    level: &mut Level,
    upper_stock: &[Vec<Point>],
    tolerance: f64,
) -> Result<bool, String> {
    let section = &mut level.section;
    if upper_stock.is_empty() || section.removable_polylines.is_empty() {
        return Ok(true);
    }
    // The outer offset must enclose the forbidden capsule, even between
    // the vertices of each rounded join. Include integer quantization and
    // the posted tool-centre rounding allowance.
    let reserve = SAG + 2. / GRID + crate::tolerance::POSTED_TOLERANCE_MM;
    let stop = axial_offset(
        &rings(upper_stock),
        level.tool_radius + reserve,
        EndType::Polygon,
    )?;
    if stop.is_empty() {
        return Err("Roughing axial stock exclusion vanished".into());
    }
    let original = rings(&section.centre_domain_polylines);
    let domain = axial_boolean(ClipType::Difference, &original, &stop)?;
    let reachable = axial_offset(&original, level.tool_radius, EndType::Polygon)?;
    let within_tolerance = axial_offset(&domain, level.tool_radius + tolerance, EndType::Polygon)?;
    let lost = axial_boolean(ClipType::Difference, &reachable, &within_tolerance)?;
    let target = rings(&section.removable_polylines);
    if !axial_boolean(ClipType::Intersection, &target, &lost)?.is_empty() {
        return Ok(false);
    }
    let walls = axial_boolean(
        ClipType::Union,
        &rings(&section.wall_offset_polylines),
        &stop,
    )?;
    section.centre_domain_polylines = polylines(&domain);
    section.wall_offset_polylines = polylines(&walls);
    Ok(true)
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

#[cfg(test)]
mod continuous_sweep_tests {
    use super::*;

    #[test]
    fn a_closed_cutter_run_does_not_clear_its_unswept_interior() {
        let path = [[-4., -4.], [4., -4.], [4., 4.], [-4., 4.], [-4., -4.]];
        let bounds = chipwise_geom::Aabb2::from_points(
            [[-10., -10.], [10., 10.]]
                .into_iter()
                .map(chipwise_geom::Point2::from_array),
        );
        let upper = uncut_upper_stock(bounds, path.windows(2).map(|p| [p[0], p[1]]), 1., &|| false)
            .unwrap();
        let upper = rings(&upper);
        let remains = |point| {
            upper
                .iter()
                .filter(|ring| {
                    point_in_polygon(scaled(point), ring) == PointInPolygonResult::IsInside
                })
                .count()
                % 2
                == 1
        };
        assert!(remains([0., 0.]));
        assert!(remains([8., 8.]));
        assert!(!remains([4., 0.]));
    }

    #[test]
    fn an_axial_stock_corner_excludes_the_round_envelope_between_vertices() {
        let square =
            |low: f64, high: f64| vec![vec![[low, low], [high, low], [high, high], [low, high]]];
        let mut level = Level {
            level: 0,
            top: 3.,
            depth: 0.,
            tool_radius: 2.,
            stepover: 1.,
            max_engagement_rad: 1.,
            section: Section {
                stock_polylines: square(-8., 8.),
                removable_polylines: square(-7., -5.),
                centre_domain_polylines: square(-8., 8.),
                wall_offset_polylines: vec![],
                protected_polylines: vec![],
            },
        };
        assert!(restrict_upper_stock(&mut level, &square(0., 1.), 0.1).unwrap());
        let domain = rings(&level.section.centre_domain_polylines);
        let radius = level.tool_radius + crate::tolerance::POSTED_TOLERANCE_MM;
        for i in 0..=64 {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(i) / 64.;
            let (sin, cos) = chipwise_trig::sin_cos(angle);
            let point = scaled([1. + radius * cos, 1. + radius * sin]);
            assert_eq!(
                domain
                    .iter()
                    .filter(|ring| point_in_polygon(point, ring) == PointInPolygonResult::IsInside)
                    .count()
                    % 2,
                0,
                "entered the rounded keepout at {angle}"
            );
        }
    }

    #[test]
    fn partitions_preserve_open_caps_closed_holes_and_crossing_joins() {
        use std::f64::consts::TAU;
        for (segments, radius) in [(127, 0.8), (128, 1.5), (159, 3.), (254, 0.8)] {
            for (kind, closed) in [("arc", false), ("circle", true), ("figure eight", true)] {
                let path: Path64 = (0..=segments)
                    .map(|i| {
                        let t = TAU * f64::from(i) / f64::from(segments);
                        let (x, y) = match kind {
                            "arc" => (chipwise_trig::cos(t * 0.75), chipwise_trig::sin(t * 0.75)),
                            "circle" => (chipwise_trig::cos(t), chipwise_trig::sin(t)),
                            _ => (chipwise_trig::sin(t), chipwise_trig::sin(2. * t)),
                        };
                        scaled([x * 12., y * 10.])
                    })
                    .collect();
                assert_eq!(path.first() == path.last(), closed);
                let original = sweep(&path, radius);
                let pieces = continuous_sweep(path, radius, &|| false).unwrap();
                assert!(!original.is_empty());
                assert_eq!(original.len(), pieces.len(), "{kind}, {segments}");
                for (a, b) in [(&original, &pieces), (&pieces, &original)] {
                    let outside =
                        difference_64(a, &offset(b, SAG, EndType::Polygon), FillRule::NonZero);
                    assert!(
                        outside.is_empty(),
                        "{kind}, {segments} exceeds offset tolerance"
                    );
                }
            }
        }
    }

    #[test]
    fn interrupted_sweep_discards_the_entire_report() {
        let points = (0..256).map(|i| scaled([f64::from(i), 0.])).collect();
        let checks = std::cell::Cell::new(0);
        let result = continuous_sweep(points, 2., &|| {
            checks.set(checks.get() + 1);
            checks.get() == 6
        });
        assert!(result.is_err());
        assert_eq!(checks.get(), 6);
    }
}

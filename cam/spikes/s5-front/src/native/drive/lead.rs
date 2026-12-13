//! Cutting lead from a cleared landing to a pass whose direct drop meets stock.

use chipwise_geom::{Aabb2, Aabb3, Contour2, Point2, Point3, PointIn, Region2, Seg2, Vec2};
use chipwise_stockview::{PlaneFrame, Region, StockView};

use crate::{
    section::{LINK_MARGIN, Level, Point},
    tolerance::POSTED_TOLERANCE_MM,
};

/// A feed from a cleared pocket into a shallow rim. Only the part of the
/// rim under the terminal cutting disc can be touched. The candidate itself
/// is offered as a fed cut, with its own audited, noncutting arrival.
pub(in crate::native) fn side_lead(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    to: Point,
    level: &Level,
    pitch: f64,
    blank_top: f64,
    max_axial: f64,
    abandoned: impl Fn() -> bool,
) -> Option<Point> {
    if abandoned() {
        return None;
    }
    let radius = level.tool_radius;
    let to = Point2::from_array(to);
    let step_angle = (1.0 - level.stepover / radius).acos();
    // The cap meets two sides of the leading circumference. Its full width
    // must fit inside the allowed one-sided engagement angle.
    let cap = radius * (1.0 - (0.5 * level.max_engagement_rad.min(step_angle)).cos());
    let reserve = pitch + LINK_MARGIN;
    let length = cap + reserve;
    let clip = Aabb2 { min: to, max: to }.expanded(radius + length + 2.0 * reserve);
    let section = stock.section_above(frame, Some(clip), pitch).ok()?;
    let nearest = section
        .region
        .components()
        .iter()
        .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
        .map(|rim| rim.closest_point(to))
        .min_by(|a, b| a.distance_squared(to).total_cmp(&b.distance_squared(to)))?;
    let away = (to - nearest).try_normalize()?;
    // The launch reads the usual landing frame. The load proof must start
    // at the lower commanded tip plane. Its open lower face excludes stock
    // merely touching the floor. Reserve only enough for closed-box rounding.
    let bounds = stock.material_bounds()?;
    let scale = bounds.min.abs().max(bounds.max.abs()).max_element();
    let floor = -POSTED_TOLERANCE_MM + 64.0 * f64::EPSILON * (1.0 + scale);
    let stock_top = blank_top - level.depth - POSTED_TOLERANCE_MM;
    for turns in [0.0, 0.125, -0.125, 0.25, -0.25] {
        let (sin, cos) = (turns * std::f64::consts::PI).sin_cos();
        let away = Vec2::new(cos * away.x - sin * away.y, sin * away.x + cos * away.y);
        let from = to + away * length;
        if !super::super::inputs::landing_clear(&section.region, from, radius, pitch) {
            continue;
        }
        let proved = |lower, front| {
            lead_clear(
                stock,
                frame,
                from,
                to,
                radius,
                [lower, stock_top],
                front,
                &abandoned,
            )
        };
        let radial = proved(floor, radius - cap);
        let axial = proved(max_axial - POSTED_TOLERANCE_MM, radius);
        if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
            eprintln!(
                "lead bound level={} angle={turns} radial={radial} axial={axial} cap={cap:.3}",
                level.level
            );
        }
        if radial && axial {
            return Some(from.to_array());
        }
    }
    None
}

/// The shortcut has to remain in the exact centre domain the planner
/// admitted, including any holes or excluded held stock.
pub(in crate::native) fn wall_chord_in_domain(
    domain: &[Vec<Point>],
    from: Point,
    to: Point,
) -> bool {
    let contours = domain.iter().map(|ring| {
        let mut points: Vec<_> = ring.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        points.dedup();
        if points.first() == points.last() {
            points.pop();
        }
        Contour2::from_bulges(&points, true, POSTED_TOLERANCE_MM)
    });
    let Ok(contours) = contours.collect::<Result<Vec<_>, _>>() else {
        return false;
    };
    Region2::from_contours(contours, POSTED_TOLERANCE_MM)
        .and_then(|domain| {
            domain.segment_intervals(Seg2::Line {
                from: Point2::from_array(from),
                to: Point2::from_array(to),
            })
        })
        .is_ok_and(|intervals| intervals.as_slice() == [0.0..1.0])
}

/// Prove a horizontal wall chord only sees stock in the permitted strip
/// on its right. At each tip pose the strip clips the leading semicircle
/// to at most the programmed engagement angle.
pub(in crate::native) fn wall_band_clear(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    from: Point,
    to: Point,
    level: &Level,
    max_axial: f64,
    abandoned: &impl Fn() -> bool,
) -> bool {
    let from = Point2::from_array(from);
    let to = Point2::from_array(to);
    let length = from.distance(to);
    if length <= 1e-5 {
        return true;
    }
    let radius = level.tool_radius;
    let width = level
        .stepover
        .min(radius * (1.0 - level.max_engagement_rad.cos()));
    let Some(bounds) = stock.material_bounds() else {
        return false;
    };
    let scale = bounds.min.abs().max(bounds.max.abs()).max_element();
    let floor = -POSTED_TOLERANCE_MM + 64.0 * f64::EPSILON * (1.0 + scale);
    clear_sweep(
        stock,
        frame,
        from,
        to,
        radius,
        [floor, max_axial - POSTED_TOLERANCE_MM],
        Aabb2 {
            min: Point2::new(-length - radius, -radius + width),
            max: Point2::new(radius, radius),
        },
        abandoned,
    )
}

/// Prove the part of the swept cylinder outside the permitted front cap
/// empty by covering it with part-frame boxes. Extruding the full XY sweep
/// above the axial limit proves the lead respects the operation's axial engagement limit.
fn lead_clear(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    from: Point2,
    to: Point2,
    radius: f64,
    [low, top]: [f64; 2],
    front: f64,
    abandoned: &impl Fn() -> bool,
) -> bool {
    clear_sweep(
        stock,
        frame,
        from,
        to,
        radius,
        [low, top],
        Aabb2 {
            min: Point2::new(-from.distance(to) - radius, -radius),
            max: Point2::new(front, radius),
        },
        abandoned,
    )
}

#[allow(clippy::too_many_arguments)]
fn clear_sweep(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    from: Point2,
    to: Point2,
    radius: f64,
    [low, top]: [f64; 2],
    outline: Aabb2,
    abandoned: &impl Fn() -> bool,
) -> bool {
    if abandoned() {
        return false;
    }
    if top <= low {
        return true;
    }
    let uncertainty = stock.sampling_error();
    if !uncertainty.is_finite() || uncertainty < 0.0 {
        return false;
    }
    let travel = to - from;
    let length = travel.length();
    if length == 0.0 {
        return false;
    }
    let forward = travel / length;
    let across = Vec2::new(-forward.y, forward.x);
    let mut pending = vec![(outline, 0)];
    while let Some((area, depth)) = pending.pop() {
        if abandoned() {
            return false;
        }
        // Closest lateral point of this box to the straight centre track.
        let along = area.min.x.max(-length - area.max.x).max(0.0);
        let side = area.min.y.max(-area.max.y).max(0.0);
        if along.hypot(side) > radius {
            continue;
        }
        let world = |xy: Point2, z| {
            let at = to + forward * xy.x + across * xy.y;
            frame
                .apply_point(PointIn::new(Point3::new(at.x, at.y, z)))
                .into_inner()
        };
        let corners = [
            area.min,
            Point2::new(area.min.x, area.max.y),
            Point2::new(area.max.x, area.min.y),
            area.max,
        ];
        let volume = Aabb3::from_points(
            corners
                .into_iter()
                .flat_map(|xy| [world(xy, low), world(xy, top)]),
        );
        // A box answer can leave material within the model's sampling
        // error of its boundary. Pad that query, or require direct coverage
        // of this exact box by a prior cut. An unsupported proof stays open.
        let rounding =
            64.0 * f64::EPSILON * (1.0 + volume.max.abs().max(volume.min.abs()).max_element());
        if stock.proves_clear(&Region::Box(volume.expanded(uncertainty + rounding)), 0.0)
            || (uncertainty > 0.0 && stock.proves_clear(&Region::CutHistoryBox(volume), 0.0))
        {
            continue;
        }
        // Unresolved at the last subdivision is a refusal, including at
        // a boundary where a box may extend into the permitted cap.
        if depth == 6 {
            return false;
        }
        let mid = area.center();
        for corner in corners {
            pending.push((
                Aabb2 {
                    min: corner.min(mid),
                    max: corner.max(mid),
                },
                depth + 1,
            ));
        }
    }
    true
}

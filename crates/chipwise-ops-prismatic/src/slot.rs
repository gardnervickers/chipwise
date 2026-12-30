//! Bounded axial slotting with a centreline opening and climb wall passes.

mod channel;
use channel::Channel;
pub use channel::{between_rims, extend_mouths};
use chipwise_geom::plane2d::Contour2;
use std::sync::OnceLock;

use chipwise_camcore::{
    chart::StandardChart,
    link::{EntryStyle, FinishStockLimits, LinkOptions, OrderingMode},
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point2, Point3, PointIn, Unit3, UnitIn, Vec2, plane2d::Seg2};
use chipwise_toolpath::MoveKind;
use serde::Deserialize;

/// Default zigzag ramp incline in degrees.
pub const DEFAULT_RAMP_ANGLE_DEG: f64 = 3.0;
const MAX_LEVELS: usize = 4096;
const MAX_TRACKS: usize = 512;
const CHIP_STATION_SPACING_MM: f64 = 5.0;

/// Geometry at one end of a straight slot.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotEnd {
    /// A semicircle centred at the supplied endpoint.
    Round,
    /// A straight end wall perpendicular to the axis at the supplied endpoint.
    Square,
    /// An end wall with the supplied corner radius at both sides.
    Filleted(f64),
    /// An open mouth at the supplied endpoint.
    Open,
}

/// A straight slot in planar chart millimetres.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    /// First cap centre, end wall or open mouth.
    pub a: Point2,
    /// Second cap centre, end wall or open mouth.
    pub b: Point2,
    /// End geometry in a, b order.
    pub ends: [SlotEnd; 2],
    /// Nominal width.
    pub width: f64,
    /// Local rim height for chip evacuation.
    pub top: f64,
    /// Nominal lower surface.
    pub floor: f64,
}

/// Slotting parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotOptions {
    /// Maximum thickness of a new axial layer.
    pub stepdown_mm: f64,
    /// Maximum radial expansion after the centreline opening.
    pub stepover_mm: f64,
    /// Material reserved for the wall cleanup at each layer.
    pub rough_wall_allowance_mm: f64,
    /// Material to leave on the finished walls.
    pub radial_allowance_mm: f64,
    /// Material to leave above the nominal floor.
    pub bottom_allowance_mm: f64,
    /// Minimum distance above the automatic clearance enclosure.
    pub extra_clearance_mm: f64,
    /// Enable periodic withdrawals for chip evacuation.
    pub chip_clearance: bool,
    /// Zigzag ramp incline from the level plane, in degrees.
    pub ramp_angle_deg: f64,
}

/// The residual in an internal corner, in chart coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerLeftover {
    /// Nominal corner at the deepest programmed level.
    pub at: Point3,
    /// Cutter radius.
    pub radius_mm: f64,
    /// Distance to the machined edge along the corner bisector.
    pub remaining_mm: f64,
}

/// Readouts from the generated geometry before fixture clipping.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotReport {
    /// Traversal depths in execution order.
    pub depths_mm: Vec<f64>,
    /// Whether the selected diameter fills the slot within tolerance.
    pub full_width: bool,
    /// Inaccessible corners.
    pub leftovers: Vec<CornerLeftover>,
}

/// Open a constant-width slot in bounded layers, cleaning its walls before descending.
pub struct Slotting {
    slot: Slot,
    options: SlotOptions,
    guide: Option<Contour2>,
    mesh_reserve_mm: f64,
    report: OnceLock<SlotReport>,
}

impl Slotting {
    /// Create a strategy for a single resolved slot.
    pub const fn new(slot: Slot, options: SlotOptions) -> Self {
        Self {
            slot,
            options,
            guide: None,
            mesh_reserve_mm: 0.0,
            report: OnceLock::new(),
        }
    }

    /// Replace the straight axis with a directed channel. Closed guides
    /// carry no caps. The slot still supplies width, top and floor.
    pub fn with_guide(mut self, guide: Option<Contour2>) -> Self {
        self.guide = guide;
        self
    }

    /// Reserve the tessellation error of curved walls when generating cuts.
    pub const fn with_mesh_reserve(mut self, reserve_mm: f64) -> Self {
        self.mesh_reserve_mm = reserve_mm;
        self
    }

    /// Get the report from the first successful pattern generation.
    pub fn report(&self) -> Option<&SlotReport> {
        self.report.get()
    }

    /// Certify each layer against the stock left by the preceding accepted cuts.
    pub fn link_options(&self, diameter: f64) -> LinkOptions {
        LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                finish: Some(FinishStockLimits {
                    max_depth_mm: self.options.stepdown_mm,
                    skin_mm: self.options.stepdown_mm,
                    max_width_mm: diameter,
                }),
                margin: 0.0,
                local_clearance: true,
                ..Default::default()
            },
            schedule: chipwise_camcore::link::ScheduleOptions {
                ordering: OrderingMode::AsPrepared,
                ..Default::default()
            },
            clearance: chipwise_camcore::link::ClearanceOptions {
                safe_distance: self.options.extra_clearance_mm.max(2.0),
                ..Default::default()
            },
            transfers: chipwise_camcore::link::TransferOptions {
                chip_clearance: self.options.chip_clearance,
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: vec![EntryStyle::RampZigzag {
                    ramp_angle: self.options.ramp_angle_deg.to_radians(),
                }],
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

impl Pattern for Slotting {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |detail: &str| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                detail,
            )
        };
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::UnsupportedChart,
                "Slotting requires a planar chart.",
            ));
        };
        let Some(stock) = ctx.stock else {
            return Err(invalid("Slotting requires an incoming stock model."));
        };
        let extent = |direction| {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
            let axis = frame.apply_unit(UnitIn::new(direction)).into_inner();
            crate::stock_extent(stock, origin, axis)
                .map_err(|err| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::CollisionUnresolved,
                        format!("Could not measure slot stock: {err}"),
                    )
                })?
                .ok_or_else(|| invalid("The stock enclosure is empty."))
        };
        let [_, stock_top] = extent(Unit3::Z)?;
        let options = self.options;
        let slot = self.slot;
        let radius = ctx.cutter.profile().max_radius();
        let tolerance = ctx.tolerance.total();
        let radial_allowance = options.radial_allowance_mm + self.mesh_reserve_mm;
        let finish = slot.width / 2.0 - radius - radial_allowance;
        let floor = slot.floor + options.bottom_allowance_mm;
        if !matches!(ctx.cutter.shape(), CutterShape::Flat { .. }) {
            return Err(invalid("Select a flat end mill for slotting."));
        }
        if !([slot.width, options.stepdown_mm, options.stepover_mm]
            .into_iter()
            .all(|n| n.is_finite() && n > 0.0)
            && [
                options.rough_wall_allowance_mm,
                options.radial_allowance_mm,
                options.bottom_allowance_mm,
                options.extra_clearance_mm,
                self.mesh_reserve_mm,
            ]
            .into_iter()
            .all(|n| n.is_finite() && n >= 0.0)
            && slot.a.is_finite()
            && slot.b.is_finite()
            && slot.top.is_finite()
            && floor.is_finite()
            && slot.ends.iter().all(|end| match end {
                SlotEnd::Filleted(radius) => *radius > 0.0 && *radius < slot.width / 2.0,
                _ => true,
            })
            && floor < slot.top)
        {
            return Err(invalid(
                "Slotting needs finite geometry, positive step sizes and nonnegative allowances.",
            ));
        }
        // Later refusals are about this slot: locate them at its middle.
        let middle = self
            .guide
            .as_ref()
            .map_or_else(|| slot.a.midpoint(slot.b), |g| g.point_at(g.length() / 2.));
        let refusal = |kind, detail: String| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                Some(
                    frame
                        .apply_point(PointIn::new(Point3::new(middle.x, middle.y, slot.top)))
                        .into_inner(),
                ),
                kind,
                detail,
            )
        };
        let at_slot = |detail| refusal(PlanErrorKind::InvalidInput, detail);
        let fit = if self.guide.is_some() {
            channel::EPS
        } else {
            tolerance / 2.
        };
        if finish < -fit {
            return Err(at_slot(format!(
                "The {:.3} mm cutter cannot fit the {:.3} mm slot with the programmed wall allowance.",
                2.0 * radius,
                slot.width
            )));
        }
        if slot.top - floor > ctx.cutter.flute_length() + tolerance {
            return Err(refusal(
                PlanErrorKind::InsufficientFluteLength,
                format!(
                    "The {:.3} mm deep slot is deeper than the cutter's {:.3} mm exposed flute length.",
                    slot.top - floor,
                    ctx.cutter.flute_length()
                ),
            ));
        }
        let full_width = finish <= fit;
        let finish = if full_width { 0.0 } else { finish };
        let has_end_walls = slot
            .ends
            .iter()
            .any(|end| matches!(end, SlotEnd::Square | SlotEnd::Filleted(_)));
        let tracks = track_offsets(finish, options, radius, has_end_walls)
            .ok_or_else(|| invalid("The slot stepover requires too many radial tracks."))?;
        enum Axis {
            Straight(Profile),
            Curved(Channel),
        }
        let axis = if let Some(guide) = &self.guide {
            let mut extra = [0.; 2];
            for (i, (point, outward)) in Channel::mouths(guide).into_iter().enumerate() {
                if slot.ends[i] == SlotEnd::Open {
                    let axis = Unit3::new(outward.extend(0.))
                        .ok_or_else(|| invalid("Invalid slot end direction."))?;
                    extra[i] = (extent(axis)?[1] - point.dot(outward)).max(0.) + radius + tolerance;
                }
            }
            let guide = extend_mouths(guide, extra).map_err(|e| at_slot(e.into()))?;
            Axis::Curved(
                Channel::new(guide, slot, &tracks, radius, radial_allowance, floor)
                    .map_err(|e| at_slot(e.into()))?,
            )
        } else {
            let along = if slot.ends.contains(&SlotEnd::Open) {
                let axis = Unit3::new((slot.b - slot.a).extend(0.0)).ok_or_else(|| {
                    at_slot("The slot has no tool-centre travel between its ends.".into())
                })?;
                extent(axis)?
            } else {
                [0.0; 2]
            };
            let profile = Profile::new(slot, radius, radial_allowance, along, tolerance)
                .ok_or_else(|| {
                    at_slot("The slot has no tool-centre travel between its ends.".into())
                })?;
            Axis::Straight(profile)
        };
        let open = match &axis {
            Axis::Straight(p) => p.open(),
            Axis::Curved(c) => c.open(),
        };
        let top = stock_top.max(slot.top);
        let count = ((top - floor) / options.stepdown_mm).ceil();
        if count > MAX_LEVELS as f64 {
            return Err(invalid("The slot stepdown requires too many axial levels."));
        }
        let stepdown = (top - floor) / count;
        let mut passes = Vec::with_capacity(count as usize);
        let mut depths = Vec::with_capacity(count as usize);
        let mut previous = top;
        let mut remaining = channel::MAX_SEGMENTS;
        for level in 1..=count as usize {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let depth = if level == count as usize {
                floor
            } else {
                top - level as f64 * stepdown
            };
            let cavity = slot.top - depth;
            let deep = !open && cavity > 5.0 * radius;
            let path = match &axis {
                Axis::Curved(c) => c
                    .layer(
                        previous + tolerance,
                        depth,
                        options.ramp_angle_deg,
                        deep,
                        &mut remaining,
                    )
                    .map_err(|e| at_slot(e.into()))?,
                Axis::Straight(profile) => {
                    let (start, end) = profile.spine();
                    let middle = start.midpoint(end);
                    let mut path = Layer::new(
                        if profile.open() { start } else { middle },
                        if profile.open() {
                            depth
                        } else {
                            previous + tolerance
                        },
                    );
                    if !profile.open() {
                        if !path.ramp(start, end, depth, options.ramp_angle_deg) {
                            return Err(at_slot(
                                "The slot is too short to fit a centreline ramp at this stepdown."
                                    .into(),
                            ));
                        }
                        path.line(start, depth, MoveKind::Cut);
                    }
                    if deep {
                        let stations =
                            (start.distance(end) / CHIP_STATION_SPACING_MM).ceil() as usize;
                        for index in 1..stations {
                            path.line(
                                start.lerp(end, index as f64 / stations as f64),
                                depth,
                                MoveKind::Cut,
                            );
                        }
                    }
                    path.line(end, depth, MoveKind::Cut);
                    for &offset in &tracks {
                        profile.track(&mut path, offset, depth);
                    }
                    path.line(
                        if profile.open() { start } else { middle },
                        depth,
                        MoveKind::Cut,
                    );
                    path
                }
            };
            let mut info = PassInfo::cut(passes.len() as u32, depth);
            info.prepared_entry = true;
            info.closed_cavity_depth_mm = deep.then_some(cavity);
            passes.push(Pass::Chart {
                info,
                path: path.finish(),
                projection: None,
            });
            depths.push(depth);
            previous = depth;
        }
        let _ = self.report.set(SlotReport {
            depths_mm: depths,
            full_width,
            leftovers: match axis {
                Axis::Straight(p) => p.leftovers(floor, finish),
                Axis::Curved(c) => c.leftovers(),
            },
        });
        Ok(passes)
    }
}

fn track_offsets(
    finish: f64,
    options: SlotOptions,
    radius: f64,
    has_end_walls: bool,
) -> Option<Vec<f64>> {
    // Successive square offsets can diverge diagonally at a corner.
    let diagonal = if has_end_walls { 2.0_f64.sqrt() } else { 1.0 };
    let max_step = options.stepover_mm.min(radius) / diagonal;
    let rough = (finish - options.rough_wall_allowance_mm).max(0.0);
    let mut offsets = Vec::new();
    for (from, to) in [(0.0, rough), (rough, finish)] {
        let count = ((to - from) / max_step).ceil() as usize;
        if count > MAX_TRACKS {
            return None;
        }
        for i in 1..=count {
            offsets.push(if i == count {
                to
            } else {
                from + (to - from) * i as f64 / count as f64
            });
        }
    }
    Some(offsets)
}

struct Profile {
    slot: Slot,
    axis: Vec2,
    side: Vec2,
    centres: [Point2; 2],
    radius: f64,
    allowance: f64,
    half_width: f64,
}

impl Profile {
    fn new(
        mut slot: Slot,
        radius: f64,
        allowance: f64,
        mut along: [f64; 2],
        tolerance: f64,
    ) -> Option<Self> {
        if slot.ends[1] == SlotEnd::Open && slot.ends[0] != SlotEnd::Open {
            std::mem::swap(&mut slot.a, &mut slot.b);
            slot.ends.swap(0, 1);
            along = [-along[1], -along[0]];
        }
        let delta = slot.b - slot.a;
        let length = delta.length();
        if !length.is_finite() || length <= tolerance {
            return None;
        }
        let axis = delta / length;
        let reach = slot.width / 2.0;
        let mut centres = [slot.a, slot.b];
        for (i, point) in centres.iter_mut().enumerate() {
            let inward = if i == 0 { axis } else { -axis };
            *point = match slot.ends[i] {
                SlotEnd::Round => *point,
                SlotEnd::Square | SlotEnd::Filleted(_) => *point + inward * reach,
                SlotEnd::Open => {
                    let edge = if i == 0 { along[0] } else { -along[1] };
                    let extra = (edge - point.dot(inward)).min(0.0);
                    *point + inward * (extra - radius - tolerance)
                }
            };
        }
        ((centres[1] - centres[0]).dot(axis) > tolerance).then_some(Self {
            slot,
            axis,
            side: axis.perp(),
            centres,
            radius,
            allowance,
            half_width: slot.width / 2.0,
        })
    }

    fn open(&self) -> bool {
        self.slot.ends[0] == SlotEnd::Open
    }

    fn spine(&self) -> (Point2, Point2) {
        (self.centres[0], self.centres[1])
    }

    fn track(&self, path: &mut Layer, offset: f64, depth: f64) {
        let tip = |index, outward| {
            let extension = if self.slot.ends[index] == SlotEnd::Open {
                0.0
            } else {
                offset
            };
            self.centres[index] + outward * extension
        };
        let a = tip(0, -self.axis);
        let b = tip(1, self.axis);
        let corner = |index, tip, outward, side: Vec2| {
            let radius = match self.slot.ends[index] {
                SlotEnd::Round => offset,
                SlotEnd::Filleted(radius) => (offset - (self.half_width - radius)).max(0.0),
                SlotEnd::Square | SlotEnd::Open => 0.0,
            };
            EndCorner {
                wall: tip + side * offset - outward * radius,
                face: tip + side * (offset - radius),
                center: (radius > 1e-10).then(|| tip + side * (offset - radius) - outward * radius),
            }
        };
        path.line(b, depth, MoveKind::Cut);
        corner(1, b, self.axis, self.side).to_wall(path, depth);
        corner(0, a, -self.axis, self.side).to_end(path, depth);
        corner(0, a, -self.axis, -self.side).to_wall(path, depth);
        corner(1, b, self.axis, -self.side).to_end(path, depth);
        path.line(b, depth, MoveKind::Cut);
    }

    fn leftovers(&self, depth: f64, offset: f64) -> Vec<CornerLeftover> {
        [self.slot.a, self.slot.b]
            .into_iter()
            .enumerate()
            .filter_map(|(i, plane)| {
                let target_radius = match self.slot.ends[i] {
                    SlotEnd::Square => 0.0,
                    SlotEnd::Filleted(radius) => (radius - self.allowance).max(0.0),
                    SlotEnd::Open | SlotEnd::Round => return None,
                };
                let inset = self.half_width - offset - self.allowance;
                let remaining =
                    inset * 2.0_f64.sqrt() - self.radius - target_radius * (2.0_f64.sqrt() - 1.0);
                (remaining > 1e-9).then_some((i, plane, target_radius, remaining))
            })
            .flat_map(|(i, plane, target_radius, remaining)| {
                let inward = if i == 0 { self.axis } else { -self.axis };
                let inset = self.allowance + target_radius * (1.0 - 2.0_f64.sqrt().recip());
                [-1.0, 1.0].map(move |side| CornerLeftover {
                    at: (plane + inward * inset + self.side * side * (self.half_width - inset))
                        .extend(depth),
                    radius_mm: self.radius,
                    remaining_mm: remaining,
                })
            })
            .collect()
    }
}

struct EndCorner {
    wall: Point2,
    face: Point2,
    center: Option<Point2>,
}

impl EndCorner {
    fn to_wall(&self, path: &mut Layer, depth: f64) {
        path.line(self.face, depth, MoveKind::Cut);
        if let Some(center) = self.center {
            path.arc(self.wall, center, depth);
        }
    }

    fn to_end(&self, path: &mut Layer, depth: f64) {
        path.line(self.wall, depth, MoveKind::Cut);
        if let Some(center) = self.center {
            path.arc(self.face, center, depth);
        }
    }
}

struct Layer {
    at: Point2,
    segments: Vec<Seg2>,
    depths: Vec<f64>,
    intent: Vec<SegmentIntent>,
}

impl Layer {
    fn new(at: Point2, depth: f64) -> Self {
        Self {
            at,
            segments: Vec::new(),
            depths: vec![depth],
            intent: Vec::new(),
        }
    }

    fn push(&mut self, segment: Seg2, depth: f64, kind: MoveKind) {
        self.at = segment.to();
        self.segments.push(segment);
        self.depths.push(depth);
        self.intent.push(SegmentIntent {
            kind: Some(kind),
            feed: None,
        });
    }

    fn line(&mut self, to: Point2, depth: f64, kind: MoveKind) {
        if self.at != to {
            self.push(Seg2::Line { from: self.at, to }, depth, kind);
        }
    }

    fn arc(&mut self, to: Point2, center: Point2, depth: f64) {
        self.push(
            Seg2::Arc {
                from: self.at,
                to,
                center,
                ccw: true,
            },
            depth,
            MoveKind::Cut,
        );
    }

    fn ramp(&mut self, start: Point2, end: Point2, depth: f64, angle_deg: f64) -> bool {
        let mut z = self.depths[0];
        let slope = angle_deg.to_radians().tan();
        for to in [end, start].into_iter().cycle().take(MAX_LEVELS) {
            let step = self.at.distance(to) * slope;
            if z - depth <= step {
                self.line(self.at.lerp(to, (z - depth) / step), depth, MoveKind::Ramp);
                return true;
            }
            z -= step;
            self.line(to, z, MoveKind::Ramp);
        }
        false
    }

    fn finish(self) -> ChartPath {
        ChartPath {
            segments: self.segments,
            depths: Some(self.depths),
            intent: Some(self.intent),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::SQRT_2;

    use super::*;

    /// A round cutter of radius r that touches both walls of a square corner
    /// leaves r(√2 − 1) on the corner's bisector. A fillet takes its own
    /// share of that, and a round end or an open mouth has no corner.
    #[test]
    fn end_corners_report_what_a_round_cutter_cannot_reach() {
        // A 12 mm slot along X, 11 mm deep, cut with an 8 mm cutter.
        let radius = 4.0;
        let leftovers = |ends, allowance: f64| {
            let slot = Slot {
                a: Point2::new(2.0, 42.0),
                b: Point2::new(33.0, 42.0),
                ends,
                width: 12.0,
                top: 0.0,
                floor: -11.0,
            };
            let finish = slot.width / 2.0 - radius - allowance;
            Profile::new(slot, radius, allowance, [slot.a.x, slot.b.x], 1e-6)
                .unwrap()
                .leftovers(-11.0, finish)
        };
        let unreached = radius * (SQRT_2 - 1.0);

        // Only the closed end has corners: one on each wall, at the floor.
        let square = leftovers([SlotEnd::Open, SlotEnd::Square], 0.0);
        assert_eq!(
            square.iter().map(|corner| corner.at).collect::<Vec<_>>(),
            [
                Point3::new(33.0, 36.0, -11.0),
                Point3::new(33.0, 48.0, -11.0)
            ]
        );
        for corner in &square {
            assert_eq!(corner.radius_mm, radius);
            assert!((corner.remaining_mm - unreached).abs() < 1e-12);
        }
        assert_eq!(leftovers([SlotEnd::Square, SlotEnd::Square], 0.0).len(), 4);

        // Stock left on the walls moves the corner in with them; what the
        // cutter cannot reach stays the same.
        let allowed = leftovers([SlotEnd::Open, SlotEnd::Square], 0.1);
        assert_eq!(allowed.len(), 2);
        for (corner, y) in allowed.iter().zip([36.1, 47.9]) {
            assert!((corner.at - Point3::new(32.9, y, -11.0)).length() < 1e-12);
            assert!((corner.remaining_mm - unreached).abs() < 1e-12);
        }

        // A 1 mm fillet leaves (r − 1)(√2 − 1); one of the cutter's own
        // radius or larger leaves nothing.
        let filleted = leftovers([SlotEnd::Open, SlotEnd::Filleted(1.0)], 0.0);
        assert_eq!(filleted.len(), 2);
        for corner in &filleted {
            assert!((corner.remaining_mm - (radius - 1.0) * (SQRT_2 - 1.0)).abs() < 1e-12);
        }
        for clean in [
            [SlotEnd::Open, SlotEnd::Filleted(radius)],
            [SlotEnd::Open, SlotEnd::Filleted(5.0)],
            [SlotEnd::Open, SlotEnd::Round],
            [SlotEnd::Round, SlotEnd::Round],
        ] {
            assert!(leftovers(clean, 0.0).is_empty(), "{clean:?}");
        }
    }

    /// Slotting levels its layers in a named plane and reads nothing before
    /// the chart, so a cylinder is an unsupported chart even without stock or
    /// with a zero stepdown, while on the plane each of those is invalid.
    #[test]
    fn slotting_unsupported_chart_before_invalid_parameters() {
        use chipwise_camcore::chart::{Chart, CylinderChart, PlaneChart};
        use chipwise_cutter::Cutter;
        use chipwise_geom::{Aabb3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
        use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
        use chipwise_toolpath::OpId;

        let plane = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cylinder = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-1.0, -2.0, -2.0),
                max: Point3::new(5.0, 2.0, 0.0),
            }),
            0.01,
        )
        .unwrap();
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap();
        let op = OpId("slot".into());
        let tolerance = ToleranceBudget::finishing();
        let cancellation = Default::default();
        let slot = Slot {
            a: Point2::ZERO,
            b: Point2::new(4.0, 0.0),
            ends: [SlotEnd::Round, SlotEnd::Round],
            width: 2.0,
            top: 0.0,
            floor: -1.0,
        };
        let options = SlotOptions {
            stepdown_mm: 0.5,
            stepover_mm: 0.25,
            rough_wall_allowance_mm: 0.1,
            radial_allowance_mm: 0.0,
            bottom_allowance_mm: 0.0,
            extra_clearance_mm: 0.0,
            chip_clearance: true,
            ramp_angle_deg: DEFAULT_RAMP_ANGLE_DEG,
        };
        let no_stepdown = SlotOptions {
            stepdown_mm: 0.0,
            ..options
        };
        let refusal = |chart: &dyn Chart, stock: Option<&dyn StockView>, options| {
            let ctx = PatternCtx {
                op: &op,
                chart,
                region: None,
                cutter: &cutter,
                tolerance: &tolerance,
                stock,
                depth: slot.floor,
                cancellation: &cancellation,
            };
            let error = Slotting::new(slot, options).generate(&ctx).unwrap_err();
            (error.stage, error.kind, error.location)
        };
        let invalid = (Stage::Pattern, PlanErrorKind::InvalidInput, None);
        let unsupported = (Stage::Pattern, PlanErrorKind::UnsupportedChart, None);
        assert_eq!(refusal(&plane, None, options), invalid);
        assert_eq!(refusal(&plane, Some(&stock), no_stepdown), invalid);
        assert_eq!(refusal(&cylinder, None, options), unsupported);
        assert_eq!(refusal(&cylinder, Some(&stock), no_stepdown), unsupported);
        assert_eq!(refusal(&cylinder, Some(&stock), options), unsupported);
    }

    #[test]
    fn open_slot_uses_directional_stock_on_either_end() {
        use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
        use chipwise_cutter::Cutter;
        use chipwise_geom::{Rigid, Vec3, glam::DQuat, tolerance::ToleranceBudget};
        use chipwise_stockview::{AnalyticStock, StockBlank};
        use chipwise_toolpath::OpId;

        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap();
        let tolerance = ToleranceBudget::finishing();
        let op = OpId("slot".into());
        let cancellation = CancellationToken::default();
        let origin = Point3::new(2., 0., -1.);
        let turn = DQuat::from_rotation_y(std::f64::consts::FRAC_PI_4);
        let chart = PlaneChart::new(Rigid::from_rotation_translation(turn, origin).unwrap());
        let center = origin + turn * Vec3::X;
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: center - turn * (Vec3::Z * 4.),
                end: center,
                radius: 5.,
            },
            0.01,
        )
        .unwrap();
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &tolerance,
            stock: Some(&stock),
            depth: -1.9,
            cancellation: &cancellation,
        };
        for (ends, edge, sign) in [
            ([SlotEnd::Open, SlotEnd::Round], -4., -1.),
            ([SlotEnd::Round, SlotEnd::Open], 6., 1.),
        ] {
            let slot = Slot {
                a: Point2::new(-3.0, 0.),
                b: Point2::new(4.0, 0.),
                ends,
                width: 2.,
                top: 0.,
                floor: ctx.depth,
            };
            let options = SlotOptions {
                stepdown_mm: 1.,
                stepover_mm: 0.5,
                rough_wall_allowance_mm: 0.,
                radial_allowance_mm: 0.,
                bottom_allowance_mm: 0.,
                extra_clearance_mm: 0.,
                chip_clearance: false,
                ramp_angle_deg: DEFAULT_RAMP_ANGLE_DEG,
            };
            let passes = Slotting::new(slot, options).generate(&ctx).unwrap();
            assert_eq!(passes.len(), 2);
            let Pass::Chart { path, .. } = &passes[0] else {
                panic!("expected a chart pass")
            };
            let entry = path.segments[0].from().x;
            assert!(
                (entry - edge - sign * (1. + tolerance.total())).abs() < 1e-9,
                "{entry}"
            );
        }
    }
}

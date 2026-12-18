// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapts profile pass and lead behavior from camlib src/contour.rs and
// src/contour/entry.rs at d05c0df8d74d. See chipwise-geom's LICENSE.camlib.md.

//! Profile oriented boundaries on a chart using the caller's tool-axis policy.

pub mod bands;
mod metric;
mod stock;
mod tab_sites;
#[cfg(test)]
mod tests;

pub use stock::{DEFAULT_RAMP_ANGLE_DEG, StockContour, StockCutting, StockReport};

use chipwise_camcore::{
    link::{LeadShape, LeadSide, LeadStyle, LinkOptions},
    pattern::{ContourPath, Pass, Pattern, PatternCtx, Tab},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_geom::{
    Aabb2, Point2, Point3, Unit2,
    plane2d::{
        Contour2, OffsetOptions, OffsetSide, Plane2dError, Region2, Seg2, plan_tabs,
        tab_positions_on_path,
    },
    tolerance::ToleranceStage,
};

use chipwise_toolpath::CompensationSide;

pub use chipwise_geom::plane2d::{TabPlacement, TabShape};

use metric::MetricFrame;

// Bound the allocation before expanding a very small stepdown into passes.
const MAX_PASSES: usize = 100_000;

/// Direction of offset from the supplied boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Toward the area enclosed by a loop, or left of an authored open chain.
    Inside,
    /// Away from the area enclosed by a loop, or right of an authored open chain.
    Outside,
    /// Trace the boundary with the cutter center.
    On,
}

impl Side {
    fn open_offset(self) -> OffsetSide {
        if self == Self::Inside {
            OffsetSide::Left
        } else {
            OffsetSide::Right
        }
    }
}

/// Ordered chart geometry. Periodic coordinates must already be unwrapped.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Boundary {
    /// Connected lines and arcs, with closure when the path encloses a region.
    pub contour: Contour2,
    /// Offset side for this boundary.
    pub side: Side,
}

/// Additional tangential travel in mm at the two authored ends of an open
/// boundary. The order is independent of the actual cut direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TangentExtensions {
    /// Distance before the first authored point.
    pub start: f64,
    /// Distance past the last authored point.
    pub end: f64,
}

/// Cutter travel for a right-hand spindle rotation viewed from the spindle.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Keep retained material on the right. On-center paths follow the authored direction.
    #[default]
    Climb,
    /// Keep retained material on the left. On-center paths reverse the authored direction.
    Conventional,
    /// Alternate the travel direction on successive passes of each open boundary.
    BothWays {
        /// Whether the first pass uses climb milling before alternating.
        climb_first: bool,
    },
}

impl Direction {
    fn climb_at(self, pass: usize) -> bool {
        match self {
            Self::Climb => true,
            Self::Conventional => false,
            Self::BothWays { climb_first } => climb_first == pass.is_multiple_of(2),
        }
    }

    pub(crate) fn clear_side(self) -> LeadSide {
        match self {
            Self::Climb => LeadSide::Left,
            Self::Conventional => LeadSide::Right,
            Self::BothWays { .. } => LeadSide::Auto,
        }
    }
}

/// Requested pass ordering, subject to the linker's precedence constraints.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Ordering {
    /// Run through all levels on one boundary before starting the next.
    #[default]
    ByLoop,
    /// Complete each level on every boundary before descending.
    ByDepth,
}

/// Cutter-centre computation and requested controller compensation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compensation {
    /// The computed path includes the tool radius and requested stock allowance.
    #[default]
    Computer,
    /// The same nominal path with a wear-only controller register.
    Wear,
}

/// Additional radial passes at the final depth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finishing {
    /// Number of finishing passes. The last leaves the programmed radial stock.
    pub count: usize,
    /// Radial increment in mm. Roughing reserves `count * stepover`.
    pub stepover: f64,
}

/// Holding tab settings. Lengths in physical millimetres along the tool path.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Tabs {
    /// Count or physical spacing, or explicit centers on the source boundary
    /// as chart positions. Arc lengths follow the unextended authored open
    /// boundary, or the offset contour for a closed boundary.
    pub placement: TabPlacement,
    /// Shape of the depth changes at either end.
    pub shape: TabShape,
    /// Desired retained material width.
    pub width: f64,
    /// Height above the final depth.
    pub height: f64,
    /// Minimum distance from a tab to a non-tangent joint.
    pub corner_clearance: f64,
    /// Extra distance from a tab to the loop seam or either open endpoint, beyond the cutter
    /// radius the tab already keeps: the reach of a lead that enters or
    /// leaves there at full depth.
    pub seam_clearance: f64,
    /// Also carry tabs on finishing and spring passes.
    pub on_finishing: bool,
}

/// Checked lead candidate. Its size is in millimetres.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Lead {
    /// Use the profile endpoint directly.
    #[default]
    None,
    /// A perpendicular line on the clear side.
    Line(f64),
    /// A tangent quarter-circle with a line fallback of the same size.
    Arc(f64),
    /// A tangent quarter-circle with a straight segment of the same length on its outer end.
    ArcWithLine(f64),
    /// An arc, a line and a vertical arc, with a perpendicular line as the
    /// fallback where the shape does not fit.
    Shape(LeadShape),
}

impl Lead {
    fn styles(self, compensation: Compensation) -> Vec<LeadStyle> {
        match self {
            Self::None => vec![LeadStyle::None],
            Self::Line(length) => vec![LeadStyle::PerpendicularLine { length }, LeadStyle::None],
            Self::Arc(_) if compensation == Compensation::Wear => vec![LeadStyle::None],
            Self::Arc(radius) => vec![
                LeadStyle::TangentArc {
                    radius,
                    vertical: false,
                },
                LeadStyle::PerpendicularLine { length: radius },
                LeadStyle::None,
            ],
            Self::ArcWithLine(size) => vec![
                LeadStyle::TangentArcWithLine {
                    radius: size,
                    length: size,
                },
                LeadStyle::None,
            ],
            // Wear compensation changes on the straight part of the lead.
            Self::Shape(shape)
                if compensation == Compensation::Wear && shape.line_length == 0.0 =>
            {
                vec![LeadStyle::None]
            }
            Self::Shape(shape) => vec![
                LeadStyle::Shape(shape),
                LeadStyle::PerpendicularLine {
                    length: shape.radius.max(shape.line_length),
                },
                LeadStyle::None,
            ],
        }
    }
}

/// Chart-space contour strategy. The operation supplies the chart, tool and axis policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    /// Boundaries in deterministic input order.
    pub boundaries: Vec<Boundary>,
    /// Starting chart depth toward the spindle.
    pub top: f64,
    /// Final chart depth, strictly below the top.
    pub floor: f64,
    /// Maximum axial increment in mm. Levels divide the total depth evenly.
    pub stepdown: f64,
    /// Radial material to retain in mm on compensated sides.
    pub radial_stock: f64,
    /// Spindle-relative cutting direction.
    pub direction: Direction,
    /// Additional radial passes at the floor.
    pub finishing: Option<Finishing>,
    /// Repeat the final tool-centre path at the floor.
    pub spring_pass: bool,
    /// Automatic placement is per boundary. Explicit XY positions each
    /// select the closest nominal boundary and must be unambiguous.
    pub tabs: Option<Tabs>,
    /// Ordering of boundaries and axial levels.
    pub ordering: Ordering,
    /// Requested controller compensation. Both modes calculate the nominal tool path.
    pub compensation: Compensation,
    /// Distance in mm a closed pass on the final wall cuts past its start,
    /// so the lead-out leaves from a wall the pass has already finished.
    /// Passes with holding tabs do not overlap.
    pub overlap: f64,
}

/// Offset topology observed on one boundary at a planned level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetNote {
    /// Zero-based boundary index in the strategy input.
    pub boundary: usize,
    /// Signed chart depth.
    pub depth: f64,
    /// Number of surviving chains. Zero denotes a skipped, collapsed offset.
    pub chains: usize,
}

/// Passes and offset diagnostics before contact and linking.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedContour {
    /// Passes in the requested order, with stable operation-local IDs.
    pub passes: Vec<Pass>,
    /// Offsets that collapsed or split.
    pub notes: Vec<OffsetNote>,
}

/// A contour with optional open travel and shared nominal tab placement.
pub struct ContourPattern<'a> {
    profile: &'a Contour,
    travel: Option<OpenTravel>,
    nominal: Option<Tabs>,
}

struct OpenTravel {
    bounds: Aabb2,
    distance: Option<f64>,
    extensions: Vec<TangentExtensions>,
}

impl ContourPattern<'_> {
    /// Place automatic holding tabs from the specified nominal dimensions
    /// before checking the actual cut and lead clearances of this setup.
    pub fn with_part_frame_tabs(mut self, nominal: Option<&Tabs>) -> Self {
        self.nominal = nominal.cloned();
        self
    }
}

impl Pattern for ContourPattern<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mode = if let Some(travel) = &self.travel {
            if !matches!(
                ctx.chart.standard(),
                Some(chipwise_camcore::chart::StandardChart::Plane(_))
            ) {
                return Err(self.profile.error(
                    ctx,
                    PlanErrorKind::InvalidInput,
                    "Stock exits require a planar millimetre chart.",
                ));
            }
            let window = travel
                .distance
                .map(|distance| travel.bounds.expanded(distance));
            if travel.extensions.len() != self.profile.boundaries.len() {
                return Err(self.profile.error(
                    ctx,
                    PlanErrorKind::InvalidInput,
                    "Supply one pair of travel distances per profile boundary.",
                ));
            }
            if travel.distance.is_some_and(|distance| !positive(distance))
                || travel
                    .extensions
                    .iter()
                    .any(|pair| !nonnegative(pair.start) || !nonnegative(pair.end))
                || window.is_some_and(|window| !window.min.is_finite() || !window.max.is_finite())
                || !travel.bounds.min.is_finite()
                || !travel.bounds.max.is_finite()
                || !travel.bounds.min.cmplt(travel.bounds.max).all()
            {
                return Err(self.profile.error(
                    ctx,
                    PlanErrorKind::InvalidInput,
                    "Supply valid stock bounds and nonnegative open travel distances.",
                ));
            }
            ProfileMode::OpenTravel {
                bounds: travel.bounds,
                window,
                extensions: &travel.extensions,
            }
        } else {
            ProfileMode::Cut
        };
        Ok(self
            .profile
            .prepare_profile_impl(ctx, mode, MAX_PASSES, self.nominal.as_ref())?
            .passes)
    }
}

// The first face hit by the outgoing tangent of a compensated pass.
// Start outside the expanded window and no further travel is required.
fn exit_distance(window: Aabb2, point: Point2, direction: Point2) -> f64 {
    if !point.cmpgt(window.min).all() || !point.cmplt(window.max).all() {
        return 0.;
    }
    let mut distance = f64::INFINITY;
    for i in 0..2 {
        if direction[i] != 0. {
            let face = if direction[i] > 0. {
                window.max[i]
            } else {
                window.min[i]
            };
            distance = distance.min((face - point[i]) / direction[i]);
        }
    }
    distance
}

impl Pattern for Contour {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.prepare_complete(ctx)?.passes)
    }
}

impl Contour {
    /// Extend both ends of each open cutter path to at least this many
    /// millimetres past the blank rectangle in the operation's plane chart.
    /// Existing longer extensions are retained. Closed loops are unchanged.
    pub fn beyond_stock(&self, bounds: Aabb2, distance: f64) -> impl Pattern + '_ {
        ContourPattern {
            profile: self,
            travel: Some(OpenTravel {
                bounds,
                distance: Some(distance),
                extensions: vec![TangentExtensions::default(); self.boundaries.len()],
            }),
            nominal: None,
        }
    }

    /// Extend open cutter paths tangentially in authored endpoint order.
    /// Holding tabs are placed on the original boundary within the nominal
    /// stock bounds. A positive exit distance also extends the path beyond
    /// those bounds. Closed boundaries are unchanged.
    pub fn with_open_travel(
        &self,
        start: f64,
        end: f64,
        bounds: Aabb2,
        distance: f64,
    ) -> ContourPattern<'_> {
        self.with_boundary_travel(
            vec![TangentExtensions { start, end }; self.boundaries.len()],
            bounds,
            distance,
        )
    }

    /// As `with_open_travel`, with one pair of distances per boundary in
    /// input order. Only open boundaries have ends to extend.
    pub fn with_boundary_travel(
        &self,
        extensions: Vec<TangentExtensions>,
        bounds: Aabb2,
        distance: f64,
    ) -> ContourPattern<'_> {
        ContourPattern {
            profile: self,
            travel: Some(OpenTravel {
                bounds,
                distance: (distance != 0.0).then_some(distance),
                extensions,
            }),
            nominal: None,
        }
    }

    /// Use the nominal guide and its part-frame orientation for
    /// automatic tab placement. Supply the same nominal tab dimensions on
    /// opposing setups. The actual passes still check their individual
    /// cutter paths, tab lifts and entry clearances.
    pub fn with_part_frame_tabs(&self, nominal: &Tabs) -> ContourPattern<'_> {
        ContourPattern {
            profile: self,
            travel: None,
            nominal: Some(nominal.clone()),
        }
    }

    /// Use the standard linker for checked leads and stock-aware connections.
    ///
    /// Direct axial approaches require a clear swept cutter. Callers may add
    /// explicit fed entry strategies for a blank that surrounds the profile.
    pub fn link_options(&self, lead_in: Lead, lead_out: Lead) -> LinkOptions {
        LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                inbound: lead_in.styles(self.compensation),
                outbound: lead_out.styles(self.compensation),
                side: if self
                    .boundaries
                    .iter()
                    .any(|boundary| boundary.side == Side::On)
                {
                    LeadSide::Auto
                } else {
                    self.direction.clear_side()
                },
                // A lead reaching the wall cuts the last of the finishing skin,
                // so its cutting edge may touch stock. Its outer end stays in air.
                // Wear leads keep their own fallback to cutting leads.
                cutting: self.compensation != Compensation::Wear,
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: Vec::new(),
                ..Default::default()
            },
            transfers: chipwise_camcore::link::TransferOptions {
                // A ring that runs along the side of the stock starts with the
                // cutter's rim on it: come down there by a straight fed drop.
                drop_beside_stock_rim: 1.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Inspect passes and skipped or split offsets. Pattern generation
    /// refuses a collapsed offset, even if other boundaries remain.
    pub fn prepare(&self, ctx: &PatternCtx<'_>) -> Result<PreparedContour, PlanError> {
        self.prepare_profile(ctx, ProfileMode::Inspect, MAX_PASSES)
    }

    fn prepare_complete(&self, ctx: &PatternCtx<'_>) -> Result<PreparedContour, PlanError> {
        self.prepare_with_tab_sites(ctx, None)
    }

    fn prepare_with_tab_sites(
        &self,
        ctx: &PatternCtx<'_>,
        nominal: Option<&Tabs>,
    ) -> Result<PreparedContour, PlanError> {
        self.prepare_profile_impl(ctx, ProfileMode::Cut, MAX_PASSES, nominal)
    }

    fn prepare_profile(
        &self,
        ctx: &PatternCtx<'_>,
        mode: ProfileMode<'_>,
        pass_limit: usize,
    ) -> Result<PreparedContour, PlanError> {
        self.prepare_profile_impl(ctx, mode, pass_limit, None)
    }

    fn prepare_profile_impl(
        &self,
        ctx: &PatternCtx<'_>,
        mode: ProfileMode<'_>,
        pass_limit: usize,
        nominal: Option<&Tabs>,
    ) -> Result<PreparedContour, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let steps = self.levels(ctx, mode, pass_limit)?;
        let pass_projection = match mode {
            ProfileMode::Band { .. } => Projection::CheckOnlyAnalytic,
            _ => Projection::CheckOnly,
        };
        let radius = ctx.cutter.profile().max_radius();
        if !positive(radius) {
            return Err(self.error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Supply a cutter with a positive, finite radius.",
            ));
        }
        let mut passes = Vec::new();
        let mut notes = Vec::new();
        let fitting_share = ctx.tolerance.share(ToleranceStage::Fitting);
        let tolerance = fitting_share / 8.0;
        let options = OffsetOptions {
            tolerance_mm: tolerance.clamp(1.0e-7, 0.01),
        };

        let layouts = self.tabs_by_boundary(ctx, tolerance)?;
        for (boundary_index, (boundary, layout)) in self.boundaries.iter().zip(layouts).enumerate()
        {
            let at = |kind, message| boundary.error(ctx, self.floor, kind, message);
            let start = boundary.contour.segments()[0].from();
            let orientation = chart_orientation(ctx, start, self.floor)
                .map_err(|message| at(PlanErrorKind::InvalidInput, message))?;
            let mut previous = None;
            let mut fixed_tab_sites = None;
            let nominal = nominal.filter(|tabs| {
                matches!(
                    tabs.placement,
                    TabPlacement::Count(_) | TabPlacement::Spacing(_)
                )
            });
            for (level, step) in steps.iter().enumerate() {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let distance = if boundary.side == Side::On {
                    0.0
                } else {
                    radius + self.radial_stock + step.finish_stock
                };
                let tabs = layout.as_ref().filter(|tabs| {
                    (!step.finishing || tabs.on_finishing) && step.depth < self.floor + tabs.height
                });
                let frame = if distance > 0.0 || tabs.is_some() {
                    MetricFrame::for_level(ctx.chart, start, step.depth)
                        .map_err(|message| at(PlanErrorKind::InvalidInput, message))?
                } else {
                    MetricFrame::IDENTITY
                };
                let cached = match &previous {
                    Some((last_frame, last_distance, _)) => {
                        *last_frame == frame && *last_distance == distance
                    }
                    None => false,
                };
                if !cached {
                    let offset = boundary
                        .offset(frame, distance, options, tolerance, fitting_share)
                        .map_err(|error| boundary.geometry_error(ctx, step.depth, error))?;
                    previous = Some((frame, distance, offset));
                }
                let Some((_, _, offset)) = &previous else {
                    continue;
                };
                let rings = &offset.rings;
                if let Some(tabs) = tabs.filter(|_| !boundary.contour.is_closed()) {
                    if rings.len() != 1 {
                        return Err(boundary.tab_error(
                            ctx,
                            step.depth,
                            frame,
                            Plane2dError::Topology(
                                "Holding tabs require one continuous open cutter path per boundary",
                            ),
                        ));
                    }
                    if fixed_tab_sites.is_none() {
                        let mut layout = nominal.unwrap_or(tabs).clone();
                        if nominal.is_some() {
                            // Lead clearance belongs to the actual cutter path.
                            layout.seam_clearance = 0.0;
                        }
                        fixed_tab_sites =
                            Some(boundary.open_tab_sites(
                                ctx, self.floor, &layout, radius, tolerance, mode,
                            )?);
                    }
                } else if tabs.is_some()
                    && let Some(nominal) = nominal
                {
                    if rings.len() != 1 {
                        return Err(boundary.tab_error(
                            ctx,
                            step.depth,
                            frame,
                            Plane2dError::Topology(
                                "Part-frame holding tabs require one closed cutter path per boundary",
                            ),
                        ));
                    }
                    if fixed_tab_sites.is_none() {
                        fixed_tab_sites =
                            Some(boundary.part_frame_tab_sites(
                                ctx, self.floor, nominal, radius, tolerance,
                            )?);
                    }
                }
                if rings.is_empty() && !matches!(mode, ProfileMode::Inspect) {
                    return Err(boundary.error(
                        ctx, step.depth, PlanErrorKind::CutterTooLarge,
                        "The cutter does not fit a required contour offset. Choose a smaller cutter or less radial stock.".into(),
                    ));
                }
                if rings.len() != 1 {
                    notes.push(OffsetNote {
                        boundary: boundary_index,
                        depth: step.depth,
                        chains: rings.len(),
                    });
                }
                for ring in rings {
                    let climb = self.direction.climb_at(level);
                    let reverse = boundary.reverse(ring, climb, orientation);
                    let ring = if reverse {
                        ring.reversed()
                    } else {
                        ring.clone()
                    };
                    let part_tabs = tabs
                        .map(|tabs| {
                            let placement = if let Some(sites) = &fixed_tab_sites {
                                project_fixed_tab_sites(
                                    &offset.source,
                                    &ring,
                                    sites,
                                    frame,
                                    distance,
                                    fitting_share,
                                    tolerance,
                                )?
                            } else if let TabPlacement::Positions(positions) = &tabs.placement {
                                let positions = positions
                                    .iter()
                                    .map(|&q| frame.physical(q))
                                    .collect::<Vec<_>>();
                                TabPlacement::ArcLengths(tab_positions_on_path(
                                    &offset.source,
                                    &ring,
                                    &positions,
                                    tabs.width / 2.0,
                                    distance + fitting_share,
                                    tolerance,
                                )?)
                            } else {
                                tabs.placement.clone()
                            };
                            tabs.for_ring(
                                &ring, self.floor, step.depth, radius, tolerance, placement,
                            )
                        })
                        .transpose()
                        .map_err(|error| boundary.tab_error(ctx, step.depth, frame, error))?;
                    let (mut contour, mut tabs) = part_tabs.unwrap_or((ring, Vec::new()));
                    if let ProfileMode::OpenTravel {
                        window, extensions, ..
                    } = mode
                        && !contour.is_closed()
                    {
                        let TangentExtensions { start, end } = extensions[boundary_index];
                        let (start, end) = if reverse { (end, start) } else { (start, end) };
                        let (extended, prefix) = boundary
                            .extend_for_travel(contour, start, end, window, tolerance)
                            .map_err(|e| boundary.geometry_error(ctx, step.depth, e))?;
                        contour = extended;
                        for tab in &mut tabs {
                            tab.at += prefix;
                        }
                    }
                    if self.overlap > 0.0
                        && tabs.is_empty()
                        && contour.is_closed()
                        && (step.finishing || step.finish_stock == 0.0)
                    {
                        contour = overlapped(&contour, self.overlap, tolerance)
                            .map_err(|error| boundary.geometry_error(ctx, step.depth, error))?;
                    }
                    let pattern = ContourPath {
                        contour,
                        depth: step.depth,
                        tabs,
                    };
                    let mut generated = pattern.generate(ctx).map_err(|error| {
                        if error.kind == PlanErrorKind::HoldingTabPlacement {
                            error
                        } else {
                            boundary.error(ctx, step.depth, error.kind, error.message)
                        }
                    })?;
                    for pass in &mut generated {
                        if let Pass::Chart {
                            path,
                            projection,
                            info,
                        } = pass
                        {
                            *projection = Some(pass_projection.clone());
                            if self.compensation == Compensation::Wear
                                && (step.finishing || step.finish_stock == 0.0)
                            {
                                info.wear = Some(if climb {
                                    CompensationSide::Left
                                } else {
                                    CompensationSide::Right
                                });
                            }
                            frame
                                .to_chart(path, tolerance)
                                .map_err(|error| boundary.geometry_error(ctx, step.depth, error))?;
                        }
                    }
                    if passes.len() + generated.len() > pass_limit {
                        return Err(at(
                            PlanErrorKind::InvalidInput,
                            "Contour exceeds the maximum number of passes.".into(),
                        ));
                    }
                    passes.extend(generated.into_iter().map(|pass| (level, pass)));
                }
            }
        }

        if passes.is_empty() {
            return Err(self.error(
                ctx,
                PlanErrorKind::CutterTooLarge,
                "Every contour offset collapsed. Choose a smaller cutter or less radial stock.",
            ));
        }
        if self.ordering == Ordering::ByDepth {
            // Stable sorting preserves the boundary and split-ring order at each level.
            passes.sort_by_key(|(level, _)| *level);
        }
        let passes = passes
            .into_iter()
            .enumerate()
            .map(|(id, (_, mut pass))| {
                if let Pass::Chart { info, .. } = &mut pass {
                    info.id = id as u32;
                }
                pass
            })
            .collect();
        Ok(PreparedContour { passes, notes })
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        mode: ProfileMode<'_>,
        pass_limit: usize,
    ) -> Result<Vec<Level>, PlanError> {
        let invalid = |message| self.error(ctx, PlanErrorKind::InvalidInput, message);
        if self.boundaries.is_empty() {
            return Err(self.error(
                ctx,
                PlanErrorKind::RegionEmpty,
                "Select at least one profile boundary.",
            ));
        }
        if matches!(self.direction, Direction::BothWays { .. })
            && (self.compensation == Compensation::Wear
                || self
                    .boundaries
                    .iter()
                    .any(|boundary| boundary.contour.is_closed()))
        {
            return Err(invalid(
                "Both ways requires open contours and computer compensation.".into(),
            ));
        }
        if self.compensation == Compensation::Wear
            && self
                .boundaries
                .iter()
                .any(|boundary| boundary.side == Side::On)
        {
            return Err(invalid(
                "Wear compensation needs an inside or outside boundary side.",
            ));
        }
        let height = self.top - self.floor;
        if !positive(height)
            || !positive(self.stepdown)
            || !nonnegative(self.radial_stock)
            || !nonnegative(self.overlap)
        {
            return Err(invalid(
                "Supply a top above the final depth, positive stepdown, and nonnegative radial stock and overlap.",
            ));
        }

        let finishing = if let Some(finishing) = self.finishing {
            if finishing.count == 0 || !positive(finishing.stepover) {
                return Err(invalid(
                    "Supply a positive number of finishing passes and a positive finishing stepover.",
                ));
            }
            if self
                .boundaries
                .iter()
                .any(|boundary| boundary.side == Side::On)
            {
                return Err(invalid(
                    "Radial finishing passes require a compensated boundary side.",
                ));
            }
            finishing
        } else {
            Finishing {
                count: 0,
                stepover: 0.0,
            }
        };
        if self.radial_stock > 0.0
            && self
                .boundaries
                .iter()
                .any(|boundary| boundary.side == Side::On)
        {
            return Err(invalid(
                "Radial stock requires a compensated boundary side.",
            ));
        }

        if let Some(tabs) = &self.tabs {
            let tab_top = self.floor + tabs.height;
            if !positive(tabs.width)
                || !(self.floor < tab_top && tab_top <= self.top)
                || !nonnegative(tabs.corner_clearance)
                || !nonnegative(tabs.seam_clearance)
                || matches!(&tabs.placement, TabPlacement::Count(0))
                || matches!(&tabs.placement, TabPlacement::Spacing(value) if !positive(*value))
                || matches!(&tabs.shape, TabShape::Trapezoid { rise_per_mm } if !positive(*rise_per_mm))
            {
                return Err(self.error(
                    ctx,
                    PlanErrorKind::HoldingTabPlacement,
                    "Supply positive tab sizes and placement, a tab top within the cut, and nonnegative corner clearance.",
                ));
            }
        }
        let reserve = finishing.stepover * finishing.count as f64;
        if !(reserve + self.radial_stock).is_finite() {
            return Err(invalid(
                "Finishing stepover and count produce an unrepresentable radial offset.",
            ));
        }

        // An incoming band measures the stock standing above the final
        // surface. Divide only the excess over the finishing reserve. The
        // first pass takes a positive increment when there is excess.
        let (excess, increments) = match mode {
            ProfileMode::Band {
                allowance,
                max_step,
            } => {
                let excess = (allowance - reserve).max(0.0);
                (excess, ((excess / max_step).ceil() as usize).max(1))
            }
            _ => (0.0, 1),
        };
        // With no separate finishing sequence a band reaches the finished
        // wall at every depth, so spring there before moving deeper.
        let spring_each = self.spring_pass
            && matches!(mode, ProfileMode::Band { .. })
            && self.finishing.is_none();
        let spring_floor = self.spring_pass && !spring_each;
        let count = (height / self.stepdown).ceil().max(1.0) as usize;
        let total = count
            .saturating_mul(increments.saturating_add(usize::from(spring_each)))
            .saturating_add(finishing.count)
            .saturating_add(usize::from(spring_floor));
        if total.saturating_mul(self.boundaries.len()) > pass_limit {
            return Err(invalid(
                "Contour exceeds the maximum number of passes. Increase stepdown or reduce the radial pass count.",
            ));
        }

        let mut previous = self.top;
        let mut levels = Vec::with_capacity(total);
        for index in 1..=count {
            let depth = if index == count {
                self.floor
            } else {
                self.top - height * (index as f64 / count as f64)
            };
            if !(self.floor <= depth && depth < previous) {
                return Err(self.error(
                    ctx,
                    PlanErrorKind::ToleranceNotAchievable,
                    "Stepdown levels are too close to distinguish at this chart depth.",
                ));
            }
            levels.extend((0..increments).rev().map(|remaining| Level {
                depth,
                finish_stock: reserve + excess * (remaining as f64 / increments as f64),
                finishing: false,
            }));
            if spring_each {
                levels.push(Level::spring(depth));
            }
            previous = depth;
        }
        levels.extend((0..finishing.count).rev().map(|remaining| Level {
            depth: self.floor,
            finish_stock: finishing.stepover * remaining as f64,
            finishing: true,
        }));
        if spring_floor {
            levels.push(Level::spring(self.floor));
        }
        Ok(levels)
    }

    fn error(&self, ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: &str) -> PlanError {
        let location = self
            .boundaries
            .first()
            .and_then(|boundary| boundary.location(ctx, self.floor));
        PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
    }
}

#[derive(Clone, Copy)]
enum ProfileMode<'a> {
    Inspect,
    Cut,
    OpenTravel {
        bounds: Aabb2,
        window: Option<Aabb2>,
        extensions: &'a [TangentExtensions],
    },
    /// Known radial stock and maximum preparation increment, in mm.
    Band {
        allowance: f64,
        max_step: f64,
    },
}

struct Level {
    depth: f64,
    finish_stock: f64,
    finishing: bool,
}

impl Level {
    fn spring(depth: f64) -> Self {
        Self {
            depth,
            finish_stock: 0.0,
            finishing: true,
        }
    }
}

struct Offset {
    source: Contour2,
    rings: Vec<Contour2>,
}

impl Boundary {
    /// Start a closed boundary at the point nearest the given chart coordinate.
    /// Offset passes use the nearest point on each resulting ring.
    pub fn with_start_near(mut self, point: Point2, tolerance: f64) -> Result<Self, Plane2dError> {
        if !self.contour.is_closed() || !point.is_finite() || !nonnegative(tolerance) {
            return Err(Plane2dError::Topology(
                "a profile start requires a closed contour, finite point, and nonnegative tolerance",
            ));
        }
        self.contour = rotate_to_nearest(&self.contour, point, tolerance)?;
        Ok(self)
    }

    /// Start a closed boundary on its longest straight edge, where a lead has
    /// the most room, `fraction` of the way along it: 0.5 is the middle. A
    /// boundary with no straight edge, or an open one, keeps its start.
    pub fn with_start_on_longest_edge(
        self,
        fraction: f64,
        tolerance: f64,
    ) -> Result<Self, Plane2dError> {
        let seam = self
            .contour
            .segments()
            .iter()
            .filter(|segment| matches!(segment, Seg2::Line { .. }))
            .max_by(|a, b| a.length().total_cmp(&b.length()))
            .map(|segment| segment.point_at(fraction));
        match seam {
            Some(seam) if self.contour.is_closed() => self.with_start_near(seam, tolerance),
            _ => Ok(self),
        }
    }

    fn open_tab_sites(
        &self,
        ctx: &PatternCtx<'_>,
        floor: f64,
        tabs: &Tabs,
        radius: f64,
        tolerance: f64,
        mode: ProfileMode<'_>,
    ) -> Result<Vec<Point2>, PlanError> {
        let frame = MetricFrame::for_level(ctx.chart, self.contour.segments()[0].from(), floor)
            .map_err(|message| {
                self.error(ctx, floor, PlanErrorKind::HoldingTabPlacement, message)
            })?;
        let tab_error = |error| self.tab_error(ctx, floor, frame, error);
        let (mut source, _) = frame
            .to_physical(&self.contour, tolerance)
            .map_err(tab_error)?;
        let placement = match &tabs.placement {
            TabPlacement::Count(_) | TabPlacement::Spacing(_) => {
                // Use one physical direction even when travel alternates or a
                // host supplies the same open boundary from the opposite end.
                let chart_point = |point| {
                    ctx.chart
                        .lift(frame.chart(point), floor)
                        .map(|at| at.point)
                        .map_err(|error| {
                            self.error(
                                ctx,
                                floor,
                                PlanErrorKind::HoldingTabPlacement,
                                error.to_string(),
                            )
                        })
                };
                let delta = chart_point(source.segments().last().unwrap().to())?
                    - chart_point(source.segments()[0].from())?;
                let dominant = delta.abs().max_element();
                let sign = delta
                    .to_array()
                    .into_iter()
                    .find(|component| component.abs() >= dominant - tolerance)
                    .unwrap_or(0.0);
                if sign < 0.0 {
                    source = source.reversed();
                }
                tabs.placement.clone()
            }
            TabPlacement::Positions(positions) => TabPlacement::Positions(
                positions
                    .iter()
                    .map(|&point| frame.physical(point))
                    .collect(),
            ),
            _ => tabs.placement.clone(),
        };
        let plan = tabs
            .plan(&source, radius, tolerance, placement)
            .map_err(tab_error)?;
        let mut sites = Vec::with_capacity(plan.intervals().len());
        for (index, interval) in plan.intervals().iter().enumerate() {
            let along = interval.start_mm.midpoint(interval.end_mm);
            let point = source.point_at(along);
            if let ProfileMode::OpenTravel { bounds, .. } = mode {
                // OpenTravel requires a planar millimetre chart, so the
                // authored material width is measured in the same plane.
                let half = tabs.width / 2.0;
                let span = source
                    .sub_contour(along - half, along + half, tolerance)
                    .map_err(tab_error)?
                    .bounds();
                let bounds = bounds.expanded(tolerance);
                if !bounds.contains_point(frame.chart(span.min))
                    || !bounds.contains_point(frame.chart(span.max))
                {
                    return Err(tab_error(Plane2dError::TabSite {
                        number: index + 1,
                        point: Some(point),
                        reason:
                            "The tab's material width extends outside the nominal stock bounds."
                                .into(),
                    }));
                }
            }
            sites.push(frame.chart(point));
        }
        Ok(sites)
    }

    fn extend_for_travel(
        &self,
        contour: Contour2,
        mut start: f64,
        mut end: f64,
        window: Option<Aabb2>,
        tolerance: f64,
    ) -> Result<(Contour2, f64), Plane2dError> {
        if let Some(window) = window {
            let first = contour.segments()[0];
            let last = *contour.segments().last().unwrap();
            start = start.max(exit_distance(
                window,
                first.from(),
                -first.tangent_at(0.)?.get(),
            ));
            end = end.max(exit_distance(window, last.to(), last.tangent_at(1.)?.get()));
        }
        let extended = Self {
            contour,
            side: self.side,
        }
        .extended(start, end, tolerance)?
        .contour;
        let prefix = if start > 0.0 {
            extended.segments()[0].length()
        } else {
            0.0
        };
        Ok((extended, prefix))
    }

    /// Run an open boundary on past its ends in a straight line along the
    /// tangent there: `start` mm before its first point and `end` mm past
    /// its last. A closed boundary has no ends and is returned as it is.
    pub fn extended(mut self, start: f64, end: f64, tolerance: f64) -> Result<Self, Plane2dError> {
        if !nonnegative(start) || !nonnegative(end) || !nonnegative(tolerance) {
            return Err(Plane2dError::Topology(
                "a tangential extension requires finite, nonnegative distances",
            ));
        }
        let mut segments = self.contour.segments().to_vec();
        let (Some(&first), Some(&last)) = (segments.first(), segments.last()) else {
            return Ok(self);
        };
        if self.contour.is_closed() || (start == 0.0 && end == 0.0) {
            return Ok(self);
        }
        if start > 0.0 {
            let from = first.from() - first.tangent_at(0.0)?.get() * start;
            segments.insert(
                0,
                Seg2::Line {
                    from,
                    to: first.from(),
                },
            );
        }
        if end > 0.0 {
            let to = last.to() + last.tangent_at(1.0)?.get() * end;
            segments.push(Seg2::Line {
                from: last.to(),
                to,
            });
        }
        self.contour = Contour2::new(segments, false, tolerance)?;
        Ok(self)
    }

    pub(crate) fn location(&self, ctx: &PatternCtx<'_>, depth: f64) -> Option<Point3> {
        let start = self.contour.segments().first()?.from();
        ctx.chart.lift(start, depth).ok().map(|at| at.point)
    }

    fn error(
        &self,
        ctx: &PatternCtx<'_>,
        depth: f64,
        kind: PlanErrorKind,
        message: String,
    ) -> PlanError {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            self.location(ctx, depth),
            kind,
            message,
        )
    }

    fn geometry_error(&self, ctx: &PatternCtx<'_>, depth: f64, error: Plane2dError) -> PlanError {
        let kind = match error {
            Plane2dError::Resolution(_) => PlanErrorKind::ToleranceNotAchievable,
            _ => PlanErrorKind::InvalidInput,
        };
        self.error(ctx, depth, kind, error.to_string())
    }

    fn tab_error(
        &self,
        ctx: &PatternCtx<'_>,
        depth: f64,
        frame: MetricFrame,
        error: Plane2dError,
    ) -> PlanError {
        let location = match &error {
            Plane2dError::TabSite {
                point: Some(point), ..
            } => ctx
                .chart
                .lift(frame.chart(*point), depth)
                .ok()
                .map(|at| at.point),
            _ => self.location(ctx, depth),
        };
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            location,
            PlanErrorKind::HoldingTabPlacement,
            error.to_string(),
        )
    }

    fn offset(
        &self,
        frame: MetricFrame,
        distance: f64,
        options: OffsetOptions,
        tolerance: f64,
        fitting_share: f64,
    ) -> Result<Offset, Plane2dError> {
        let (source, source_error) = frame.to_physical(&self.contour, tolerance)?;
        let (rings, offset_error) = if distance == 0.0 {
            (vec![source.clone()], 0.0)
        } else if source.is_closed() {
            let delta = if self.side == Side::Inside {
                -distance
            } else {
                distance
            };
            let start = source.segments()[0].from();
            let before_region = source.approximation().total_error_mm();
            let region = Region2::from_contours(vec![source.clone()], tolerance)?;
            let offset = region.offset(delta, options)?;
            let error = (offset.approximation.total_error_mm() - before_region).max(0.0);
            let rings = offset
                .region
                .components()
                .iter()
                .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
                .map(|ring| rotate_to_nearest(ring, start, tolerance))
                .collect::<Result<Vec<_>, _>>()?;
            (rings, error)
        } else {
            let rings =
                source.offset_open_with_options(distance, self.side.open_offset(), options)?;
            let error = rings
                .iter()
                .map(|ring| ring.approximation().total_error_mm())
                .fold(0.0_f64, f64::max);
            (rings, error)
        };
        if source_error + offset_error > fitting_share - tolerance {
            return Err(Plane2dError::Resolution(
                "profile offset exceeds the geometry tolerance share",
            ));
        }
        Ok(Offset { source, rings })
    }

    fn reverse(&self, ring: &Contour2, climb: bool, positive_chart: bool) -> bool {
        if self.side == Side::On {
            return !climb;
        }
        if ring.is_closed() {
            // The offset region winds its outer edges counterclockwise and
            // its holes clockwise. Material is on the same side of every
            // directed ring for a given offset sign.
            ((self.side == Side::Outside) == climb) == positive_chart
        } else {
            // In the authored direction, retained material is opposite the open offset.
            let material_on_right = (self.side == Side::Inside) == positive_chart;
            material_on_right != climb
        }
    }
}

fn project_fixed_tab_sites(
    source: &Contour2,
    ring: &Contour2,
    sites: &[Point2],
    frame: MetricFrame,
    distance: f64,
    fitting_share: f64,
    tolerance: f64,
) -> Result<TabPlacement, Plane2dError> {
    let points = sites
        .iter()
        .map(|&point| frame.physical(point))
        .collect::<Vec<_>>();
    let positions = tab_positions_on_path(
        source,
        ring,
        &points,
        fitting_share,
        distance + fitting_share,
        tolerance,
    )?;
    let allowed = fitting_share + tolerance;
    for (index, (&point, &along)) in points.iter().zip(&positions).enumerate() {
        let hit = ring.point_at(along);
        if ((hit - point).length() - distance).abs() > allowed
            || (source.closest_point(hit) - point).length() > allowed
        {
            return Err(Plane2dError::TabSite {
                number: index + 1,
                point: Some(point),
                reason:
                    "The offset cutter path does not preserve the tab site on its source boundary."
                        .into(),
            });
        }
    }
    Ok(TabPlacement::ArcLengths(positions))
}

impl Tabs {
    fn effective_shape(&self, tolerance: f64) -> TabShape {
        match self.shape {
            // ChartPath requires a positive horizontal span for a depth change.
            TabShape::Rectangle => TabShape::Trapezoid {
                rise_per_mm: self.height / tolerance,
            },
            shape => shape,
        }
    }

    fn plan(
        &self,
        ring: &Contour2,
        radius: f64,
        tolerance: f64,
        placement: TabPlacement,
    ) -> Result<chipwise_geom::plane2d::TabPlan, Plane2dError> {
        plan_tabs(
            ring,
            &chipwise_geom::plane2d::TabOptions {
                width_mm: self.width,
                height_mm: self.height,
                tool_radius_mm: radius,
                corner_clearance_mm: self.corner_clearance,
                seam_clearance_mm: tolerance + self.seam_clearance,
                placement,
                shape: self.effective_shape(tolerance),
            },
            tolerance,
        )
    }

    fn for_ring(
        &self,
        ring: &Contour2,
        floor: f64,
        depth: f64,
        radius: f64,
        tolerance: f64,
        placement: TabPlacement,
    ) -> Result<(Contour2, Vec<Tab>), Plane2dError> {
        let plan = self.plan(ring, radius, tolerance, placement)?;
        let height = floor + self.height - depth;
        let ramp = plan.ramp_length_mm(height);
        let tabs = plan
            .intervals()
            .iter()
            .map(|interval| Tab {
                at: interval.start_mm.midpoint(interval.end_mm),
                length: interval.end_mm - interval.start_mm,
                height,
                ramp,
            })
            .collect();
        Ok((plan.contour().clone(), tabs))
    }
}

/// A closed ring followed by its first `overlap` mm, as an open path. The
/// overlap stops short of a second full turn.
fn overlapped(ring: &Contour2, overlap: f64, tolerance: f64) -> Result<Contour2, Plane2dError> {
    let mut segments = ring.segments().to_vec();
    let mut left = overlap.min(ring.length() / 2.0);
    for &segment in ring.segments() {
        let length = segment.length();
        if left <= tolerance {
            break;
        }
        if length <= left + tolerance {
            segments.push(segment);
            left -= length;
            continue;
        }
        let to = segment.point_at(left / length);
        segments.push(match segment {
            Seg2::Line { from, .. } => Seg2::Line { from, to },
            Seg2::Arc {
                from, center, ccw, ..
            } => Seg2::Arc {
                from,
                to,
                center,
                ccw,
            },
        });
        break;
    }
    Contour2::new(segments, false, tolerance)
}

fn rotate_to_nearest(
    ring: &Contour2,
    start: Point2,
    tolerance: f64,
) -> Result<Contour2, Plane2dError> {
    let mut along = 0.0;
    let mut nearest = (f64::INFINITY, 0.0);
    for &segment in ring.segments() {
        let point = segment.closest_point(start);
        let distance = point.distance_squared(start);
        if distance < nearest.0 {
            let span = match segment {
                _ if point == segment.from() => 0.0,
                _ if point == segment.to() => segment.length(),
                Seg2::Line { from, .. } => from.distance(point),
                Seg2::Arc {
                    from, center, ccw, ..
                } => Seg2::Arc {
                    from,
                    to: point,
                    center,
                    ccw,
                }
                .length(),
            };
            let length = segment.length();
            let span = if span <= tolerance {
                0.0
            } else if length - span <= tolerance {
                length
            } else {
                span
            };
            nearest = (distance, along + span);
        }
        along += segment.length();
    }
    let seam = nearest.1;
    if seam <= tolerance || along - seam <= tolerance {
        return Ok(ring.clone());
    }
    let pieces = ring.split_at(&[seam], tolerance)?;
    let segments = pieces
        .iter()
        .rev()
        .flat_map(|piece| piece.segments().iter().copied())
        .collect();
    Contour2::new(segments, true, tolerance)
}

fn chart_orientation(ctx: &PatternCtx<'_>, q: Point2, depth: f64) -> Result<bool, String> {
    let value = (|| {
        let u = ctx.chart.lift_tangent(q, depth, Unit2::X)?;
        let v = ctx.chart.lift_tangent(q, depth, Unit2::Y)?;
        let normal = ctx.chart.nominal_axis(q, depth)?;
        Ok::<_, chipwise_geom::GeomError>(u.get().cross(v.get()).dot(normal.get()))
    })()
    .map_err(|error| error.to_string())?;
    if !value.is_finite() || value.abs() < f64::EPSILON {
        return Err("The profile chart has no oriented tangent plane at the boundary.".into());
    }
    Ok(value > 0.0)
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

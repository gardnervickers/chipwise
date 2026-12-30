// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapts chamfer pass geometry from camlib src/chamfer.rs at d05c0df8d74d.
// See chipwise-geom's LICENSE.camlib.md.

//! Fixed-axis chamfering over directed, analytic part edges.
//!
//! The chart is a millimetre plane normal to the setup tool axis. The caller
//! supplies the nominal wall at its intersection with the original top plane
//! (sharp edges), or the lower border of a modeled bevel. Retained material
//! is on the left of each edge. The clearance scene supplied to the pipeline
//! may authorize removal along selected, prepared sharp edges.

mod edges;
mod removal;
mod rising;
pub use rising::Receiver;

use std::{collections::BTreeMap, sync::Mutex};

use chipwise_camcore::{
    chart::StandardChart,
    link::{LeadSide, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
    select::{Selection, Target},
};
use chipwise_cutter::{Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{
    FaceId, Point2, Point3,
    plane2d::{Contour2, OffsetOptions, OffsetSide, Region2, Seg2},
    tolerance::ToleranceStage,
};

/// A straight or circular edge, directed with retained material on its left.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Edge {
    /// Stable B-rep identifier for diagnostics.
    pub id: String,
    /// Setup-plane geometry.
    pub curve: Seg2,
    /// Height of the nominal top face above the chart origin.
    pub top: f64,
    /// Incident face IDs available for selection.
    pub faces: Vec<FaceId>,
    /// Model dimensions when the curve is the bottom of an existing bevel.
    pub modeled: Option<Bevel>,
    /// Outward wall travel per millimetre of axial depth on a sharp edge.
    pub wall_draft: f64,
}

/// Horizontal and axial legs of a modeled bevel.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bevel {
    /// Horizontal leg in millimetres.
    pub width: f64,
    /// Axial drop from the top face in millimetres.
    pub depth: f64,
}

/// Reason an edge or part of an edge was omitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SkipReason {
    /// Incoming material has no prepared wall/top intersection at this edge.
    UnpreparedStock,
    /// The selected conical band cannot cut the modeled slope or width.
    CutterMismatch,
    /// The offset collapsed before reaching the requested path.
    OffsetCollapse,
    /// Reserved for the cutter footprint at an open end of a usable stroke.
    ProtectedEnd,
    /// No stroke remains between the two protected ends of an open edge.
    TooShort {
        /// Length of the compensated path before trimming.
        path_mm: f64,
        /// Cutter footprint reserved at each end.
        end_mm: f64,
    },
    /// The pipeline could not certify cutting or assembly clearance.
    Clearance,
    /// The resolved piece did not admit an air entry.
    NoAirEntry,
}

/// A skipped edge portion, located in the part frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SkipNote {
    /// Source edge identifier.
    pub edge: String,
    /// Representative point on the source edge, in part coordinates.
    pub at: Point3,
    /// Explanation of the skip.
    pub reason: SkipReason,
    /// Located planner failure, when the stage supplied a specific reason.
    pub detail: Option<String>,
}

/// Strategy parameters, in millimetres.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Horizontal leg of the chamfer on sharp edges.
    pub width: f64,
    /// Axial distance from the start of the cone to the bottom of the bevel.
    /// When omitted, the cone extends below the bottom by a small margin.
    pub tip_offset: Option<f64>,
    /// Maximum radial width increment per pass.
    pub max_pass_width: Option<f64>,
    /// Radial material to leave on the bevel at each height.
    pub stock_to_leave: f64,
}

/// Analytic chamfer pattern; run the passes through the standard pipeline
/// with a fixed axis, check-only projection and trim-on-collision response.
pub struct Chamfer {
    edges: Vec<Edge>,
    settings: Settings,
    selection: Selection,
    source_target: Target,
    generated: Mutex<Generated>,
    receivers: BTreeMap<String, Receiver>,
    planar_reserve: f64,
    protect_sharp_caps: bool,
    local_sweeps: bool,
    guide_edges: BTreeMap<String, (usize, bool)>,
}

#[derive(Default)]
struct Generated {
    notes: Vec<SkipNote>,
    starts: Vec<Point3>,
}

impl Chamfer {
    /// Build a pattern over edges from one setup.
    pub fn new(edges: Vec<Edge>, settings: Settings, mut selection: Selection) -> Self {
        // Face selection here is incidence on the B-rep edge. The compensated
        // tip is in free space and need not project onto the incident face.
        let source_target = std::mem::take(&mut selection.target);
        Self {
            edges,
            settings,
            selection,
            source_target,
            generated: Mutex::new(Generated::default()),
            receivers: BTreeMap::new(),
            planar_reserve: 0.,
            protect_sharp_caps: false,
            local_sweeps: false,
            guide_edges: BTreeMap::new(),
        }
    }

    /// Leave the host's radial mesh reserve on unproved paths. Proved paths
    /// intersect their two analytic supports directly. All paths undergo
    /// the same subsequent protected-part and assembly checks.
    pub fn with_planar_reserve(mut self, mm: f64) -> Self {
        self.planar_reserve = mm;
        self
    }

    /// Supply the analytic upper support of each proved sharp edge. The projected
    /// wall is still directed with retained material on the left.
    pub fn with_receivers(mut self, receivers: BTreeMap<String, Receiver>) -> Self {
        self.receivers = receivers;
        self
    }

    /// Leave room for the cutter footprint at the ends of an open sharp-edge
    /// chain. Use this with a clearance scene carrying the pattern authorization.
    pub fn protect_sharp_caps(mut self) -> Self {
        self.protect_sharp_caps = true;
        self
    }

    /// Limit each analytic segment's sweep extent when a longer chord could
    /// not be certified against the narrow authorized bevel.
    pub fn with_local_sweeps(mut self) -> Self {
        self.local_sweeps = true;
        self
    }

    /// Preserve explicit chain boundaries and traversal. The reversal applies
    /// after cutter offsetting so the material side of a bevel remains fixed.
    pub fn with_guide_edges(mut self, guide_edges: BTreeMap<String, (usize, bool)>) -> Self {
        self.guide_edges = guide_edges;
        self
    }

    /// Skip notes from the latest generation, in edge order.
    pub fn notes(&self) -> Vec<SkipNote> {
        self.generated
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notes
            .clone()
    }

    /// Nominal part-frame starts in pass-ID order from the latest generation.
    pub fn pass_starts(&self) -> Vec<Point3> {
        self.generated
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .starts
            .clone()
    }

    /// Checked tangent leads of the requested radius, or direct entry for zero.
    pub fn link_options(lead_radius: f64) -> LinkOptions {
        Self::leads(lead_radius, None)
    }

    /// Start in free space beyond the bevel. An arc can run past the cap
    /// of a selected edge even when the whole cutting stroke fits. Try a
    /// normal approach and departure there, subject to the same stock,
    /// assembly and authorized-removal checks as the arcs.
    pub fn default_link_options(width: f64) -> LinkOptions {
        let reach = width + 0.65;
        Self::leads(reach, Some(reach))
    }

    fn leads(lead_radius: f64, side_length: Option<f64>) -> LinkOptions {
        let mut leads = Vec::new();
        if lead_radius > 0.0 {
            leads.push(LeadStyle::TangentArc {
                radius: lead_radius,
                vertical: false,
            });
            leads.push(LeadStyle::TangentArc {
                radius: lead_radius,
                vertical: true,
            });
        }
        if let Some(length) = side_length {
            leads.push(LeadStyle::PerpendicularLine { length });
        }
        leads.push(LeadStyle::None);
        LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                inbound: leads.clone(),
                outbound: leads,
                side: LeadSide::Right,
                cutting: true,
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: Vec::new(),
                ..Default::default()
            },
            schedule: chipwise_camcore::link::ScheduleOptions {
                ordering: OrderingMode::ShortestLink,
                ..Default::default()
            },
            stock: chipwise_camcore::link::StockOptions {
                linking: StockLinking::Incoming,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn prepared_edges(
        &self,
        ctx: &PatternCtx<'_>,
        notes: &mut Vec<SkipNote>,
    ) -> Result<Vec<(Seg2, Placement)>, PlanError> {
        validate(ctx, &self.settings, &self.edges)?;
        if !self.planar_reserve.is_finite() || self.planar_reserve < 0. {
            return Err(error(ctx, None, "Invalid radial mesh reserve."));
        }
        if self.edges.is_empty() {
            return Ok(Vec::new());
        }
        let cones = Cone::from_profile(ctx.cutter.profile());
        if cones.is_empty() {
            return Err(error(
                ctx,
                None,
                "Chamfering requires a conical cutting segment.",
            ));
        }
        let mut ready = Vec::new();
        for edge in &self.edges {
            let reserve = match self.receivers.get(&edge.id) {
                Some(receiver) if !receiver.is_level() => continue,
                Some(_) => 0.,
                None => self.planar_reserve,
            };
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            if let Target::Faces(faces) = &self.source_target
                && !edge.faces.iter().any(|face| faces.contains(face))
            {
                continue;
            }
            let width = edge
                .modeled
                .map_or(self.settings.width, |bevel| bevel.width);
            if self.settings.stock_to_leave + reserve >= width {
                continue;
            }
            let Some((cone, depth, cut)) = cones.iter().find_map(|cone| {
                let depth = edge.modeled.map_or_else(
                    || width / (cone.slope - edge.wall_draft),
                    |bevel| bevel.depth,
                );
                cone.cut(edge, width, depth, &self.settings, ctx.tolerance.total())
                    .map(|cut| (cone, depth, cut))
            }) else {
                notes.push(note(ctx, edge, 0.5, SkipReason::CutterMismatch)?);
                continue;
            };
            let placement = Placement {
                offset: cut.offset,
                top: edge.top,
                width,
                reserve,
                depth,
                tip_below_wall: cut.tip_below_wall,
                slope: cone.slope,
                wall_draft: edge.wall_draft,
                sharp: edge.modeled.is_none(),
                guide: self.guide_edges.get(&edge.id).copied(),
            };
            for curve in edges::available(ctx, edge, placement, notes)? {
                ready.push((curve, placement));
            }
        }
        Ok(ready)
    }

    fn prepare(
        &self,
        ctx: &PatternCtx<'_>,
        notes: &mut Vec<SkipNote>,
    ) -> Result<Vec<Pass>, PlanError> {
        let ready = self.prepared_edges(ctx, notes)?;
        let tolerance = ctx.tolerance.share(ToleranceStage::Fitting);
        let options = OffsetOptions {
            tolerance_mm: (tolerance / 8.0).clamp(1e-7, 0.01),
        };
        let mut passes = Vec::new();
        for (contour, placement) in edges::chain(ctx, ready, tolerance)? {
            let location = ctx
                .chart
                .lift(contour.point_at(0.0), placement.top)
                .ok()
                .map(|p| p.point);
            let paths = offset(&contour, placement.offset, options)
                .map_err(|e| error(ctx, location, format!("Cannot offset chamfer edge. {e}")))?;
            if paths.is_empty() {
                if let Some(at) = location {
                    notes.push(SkipNote {
                        edge: String::new(),
                        at,
                        reason: SkipReason::OffsetCollapse,
                        detail: None,
                    });
                }
                continue;
            }
            let width = placement.width - (self.settings.stock_to_leave + placement.reserve);
            let steps = (width / self.settings.max_pass_width.unwrap_or(width)).ceil();
            if steps > 4096.0 || steps * paths.len() as f64 + passes.len() as f64 > 100_000.0 {
                return Err(error(
                    ctx,
                    location,
                    "Chamfer width requires too many passes.",
                ));
            }
            let steps = steps as usize;
            for step in 1..=steps {
                let remaining = placement.width - width * step as f64 / steps as f64;
                let depth = placement.top - placement.depth - placement.tip_below_wall
                    + remaining / placement.slope;
                for path in &paths {
                    if path.approximation().total_error_mm() > tolerance {
                        return Err(PlanError::new(
                            ctx.op,
                            Stage::Pattern,
                            location,
                            PlanErrorKind::ToleranceNotAchievable,
                            "Chamfer offset exceeds its construction tolerance.",
                        ));
                    }
                    let mut segments =
                        if self.protect_sharp_caps && placement.sharp && !contour.is_closed() {
                            // The cutter intersects the top plane within the disc
                            // of radius offset + radial width. Keep the open ends
                            // of a chain outside this footprint.
                            let reach = (width * (2.0 * placement.offset + width)).sqrt();
                            let segments = edges::trim_ends(path, reach);
                            if segments.is_empty() {
                                // The same footprint protects all width passes.
                                if step == 1
                                    && let Some(at) = location
                                {
                                    notes.push(SkipNote {
                                        edge: String::new(),
                                        at,
                                        reason: SkipReason::TooShort {
                                            path_mm: path.length(),
                                            end_mm: reach,
                                        },
                                        detail: None,
                                    });
                                }
                                continue;
                            }
                            segments
                        } else {
                            edges::start_on_straight(
                                path,
                                (4.0 * tolerance).max(2.0 * placement.offset),
                            )
                        };
                    if placement.guide.is_some_and(|(_, reverse)| reverse) {
                        segments.reverse();
                        for segment in &mut segments {
                            *segment = segment.reversed();
                        }
                    }
                    if self.local_sweeps {
                        // Subdivide the original line or circle without a chordal substitution.
                        // A local swept enclosure fits the bevel more tightly on diagonal moves.
                        let length: f64 = segments.iter().map(|s| s.length()).sum();
                        let scale = width.max(length / 4096.).max(ctx.tolerance.total());
                        segments = segments
                            .iter()
                            .flat_map(|&segment| {
                                let count = (segment.length() / scale).ceil().max(1.) as usize;
                                (0..count).map(move |i| {
                                    edges::portion(
                                        segment,
                                        i as f64 / count as f64,
                                        (i + 1) as f64 / count as f64,
                                    )
                                })
                            })
                            .collect();
                    }
                    passes.push(Pass::Chart {
                        info: PassInfo::cut(passes.len() as u32, depth),
                        path: ChartPath::new(segments),
                        projection: Some(Projection::CheckOnly),
                    });
                }
            }
        }
        self.rising(ctx, notes, &mut passes, None)?;
        Ok(passes)
    }
}

impl Pattern for Chamfer {
    fn operation_selection(&self) -> Option<&Selection> {
        Some(&self.selection)
    }

    fn authorized_removal(
        &self,
        ctx: &PatternCtx<'_>,
    ) -> Result<chipwise_geom::removal::RemovalVolumes, PlanError> {
        let ready = self.prepared_edges(ctx, &mut Vec::new())?;
        let mut volumes = removal::volumes(ctx, ready)?;
        if !self.receivers.is_empty() {
            let mut cells = Vec::new();
            self.rising(ctx, &mut Vec::new(), &mut Vec::new(), Some(&mut cells))?;
            volumes.extend(chipwise_geom::removal::RemovalVolumes::new(cells));
        }
        Ok(volumes)
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut generated = Generated::default();
        let passes = self.prepare(ctx, &mut generated.notes)?;
        generated.starts = passes
            .iter()
            .filter_map(|pass| match pass {
                Pass::Chart { info, path, .. } => path
                    .segments
                    .first()
                    .and_then(|segment| ctx.chart.lift(segment.from(), info.depth).ok())
                    .map(|point| point.point),
                _ => None,
            })
            .collect();
        *self.generated.lock().unwrap_or_else(|e| e.into_inner()) = generated;
        Ok(passes)
    }

    fn generate_on(&self, ctx: &PatternCtx<'_>, _: &[Contour2]) -> Result<Vec<Pass>, PlanError> {
        Err(error(
            ctx,
            None,
            "Chamfering requires an edge offset and cannot use tool-on-boundary containment.",
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    reserve: f64,
    offset: f64,
    top: f64,
    width: f64,
    depth: f64,
    tip_below_wall: f64,
    slope: f64,
    wall_draft: f64,
    sharp: bool,
    guide: Option<(usize, bool)>,
}

struct Cone {
    start: ProfilePoint,
    end: ProfilePoint,
    slope: f64,
}

struct Cut {
    offset: f64,
    tip_below_wall: f64,
}

impl Cone {
    fn from_profile(profile: &Profile) -> Vec<Self> {
        profile
            .segments()
            .iter()
            .filter_map(|segment| match *segment {
                ProfileSegment::Line {
                    start,
                    end,
                    role: SegmentRole::Cutting,
                } if end.r > start.r && end.z > start.z => Some(Self {
                    start,
                    end,
                    slope: (end.r - start.r) / (end.z - start.z),
                }),
                _ => None,
            })
            .collect()
    }

    fn cut(
        &self,
        edge: &Edge,
        width: f64,
        depth: f64,
        settings: &Settings,
        tolerance: f64,
    ) -> Option<Cut> {
        if !depth.is_finite()
            || depth <= 0.0
            || edge.modeled.is_some() && (depth * self.slope - width).abs() > tolerance * 0.25
        {
            return None;
        }
        let available = self.end.z - self.start.z - depth;
        let tip = settings
            .tip_offset
            .unwrap_or_else(|| (0.05_f64).min(available * 0.5));
        if !tip.is_finite() || tip < 0.0 || tip > available {
            return None;
        }
        let tip_below_wall = self.start.z + tip;
        let radius_at_mid_depth = self.start.r + (tip + depth * 0.5) * self.slope;
        // At mid-depth the desired surface is half the radial width in from
        // the wall. Subtract that inset from the effective contact radius.
        let inset_at_mid_depth = width - depth * self.slope * 0.5;
        let offset = radius_at_mid_depth - inset_at_mid_depth;
        (offset.is_finite() && offset >= 0.0).then_some(Cut {
            offset,
            tip_below_wall,
        })
    }
}

fn offset(
    contour: &Contour2,
    distance: f64,
    options: OffsetOptions,
) -> Result<Vec<Contour2>, chipwise_geom::plane2d::Plane2dError> {
    if distance == 0.0 {
        return Ok(vec![contour.clone()]);
    }
    if !contour.is_closed() {
        return contour.offset_open_with_options(distance, OffsetSide::Right, options);
    }
    let ccw = contour.is_ccw();
    let region = Region2::from_contours(vec![contour.clone()], options.tolerance_mm)?;
    let result = region.offset(if ccw { distance } else { -distance }, options)?;
    Ok(result
        .region
        .components()
        .iter()
        .map(|component| {
            if ccw {
                component.outer.clone()
            } else {
                component.outer.reversed()
            }
        })
        .collect())
}

fn validate(ctx: &PatternCtx<'_>, settings: &Settings, edges: &[Edge]) -> Result<(), PlanError> {
    let positive = |number: f64| number.is_finite() && number > 0.0;
    let nonnegative = |number: f64| number.is_finite() && number >= 0.0;
    if !positive(settings.width)
        || !settings.tip_offset.is_none_or(nonnegative)
        || !settings.max_pass_width.is_none_or(positive)
        || !nonnegative(settings.stock_to_leave)
    {
        return Err(error(
            ctx,
            None,
            "Supply positive chamfer and pass widths, and nonnegative tip offset and stock to leave.",
        ));
    }
    if !matches!(ctx.chart.standard(), Some(StandardChart::Plane(_))) {
        return Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::UnsupportedChart,
            "Chamfering requires a planar chart.",
        ));
    }
    for edge in edges {
        if !edge.top.is_finite()
            || !positive(edge.curve.length())
            || !edge
                .modeled
                .is_none_or(|bevel| positive(bevel.width) && positive(bevel.depth))
        {
            return Err(error(
                ctx,
                None,
                format!("Invalid chamfer edge {}.", edge.id),
            ));
        }
    }
    Ok(())
}

fn lift(ctx: &PatternCtx<'_>, point: Point2, depth: f64) -> Result<Point3, PlanError> {
    ctx.chart
        .lift(point, depth)
        .map(|point| point.point)
        .map_err(|error| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                None,
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        })
}

fn note(
    ctx: &PatternCtx<'_>,
    edge: &Edge,
    fraction: f64,
    reason: SkipReason,
) -> Result<SkipNote, PlanError> {
    let depth = edge.top - edge.modeled.map_or(0.0, |bevel| bevel.depth);
    Ok(SkipNote {
        edge: edge.id.clone(),
        at: lift(ctx, edge.curve.point_at(fraction), depth)?,
        reason,
        detail: None,
    })
}

fn error(ctx: &PatternCtx<'_>, at: Option<Point3>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        at,
        PlanErrorKind::InvalidInput,
        message,
    )
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_4;

    use chipwise_camcore::chart::{Chart, CylinderChart, PlaneChart};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;

    use super::*;

    /// Chamfering offsets its edges in a named plane. Its settings are
    /// checked before the chart, so they are invalid on any chart; a cylinder
    /// is an unsupported chart; and each edge is read only on a plane.
    #[test]
    fn chamfer_unsupported_chart_after_invalid_parameters() {
        let plane = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cylinder = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
        let cutter = Cutter::new(
            CutterShape::Chamfer {
                diameter: 1.2,
                tip_diameter: 0.16,
                half_angle: FRAC_PI_4,
            },
            2.0,
        )
        .unwrap();
        let op = OpId("chamfer".into());
        let tolerance = ToleranceBudget::finishing();
        let cancellation = Default::default();
        let settings = Settings {
            width: 0.24,
            tip_offset: Some(0.1),
            max_pass_width: None,
            stock_to_leave: 0.0,
        };
        let zero_width = Settings {
            width: 0.0,
            ..settings.clone()
        };
        let edge = Edge {
            id: "south".into(),
            curve: Seg2::Line {
                from: Point2::new(-1.6, -1.5),
                to: Point2::new(1.6, -1.5),
            },
            top: 0.0,
            faces: vec![],
            modeled: None,
            wall_draft: 0.0,
        };
        let unplaced = Edge {
            top: f64::NAN,
            ..edge.clone()
        };
        let refusal = |chart: &dyn Chart, settings: &Settings, edge: &Edge| {
            let ctx = PatternCtx {
                op: &op,
                chart,
                region: None,
                cutter: &cutter,
                tolerance: &tolerance,
                stock: None,
                depth: 0.0,
                cancellation: &cancellation,
            };
            validate(&ctx, settings, std::slice::from_ref(edge))
                .err()
                .map(|error| (error.stage, error.kind, error.location))
        };
        let invalid = Some((Stage::Pattern, PlanErrorKind::InvalidInput, None));
        let unsupported = Some((Stage::Pattern, PlanErrorKind::UnsupportedChart, None));
        assert_eq!(refusal(&plane, &settings, &edge), None);
        assert_eq!(refusal(&plane, &zero_width, &edge), invalid);
        assert_eq!(refusal(&plane, &settings, &unplaced), invalid);
        assert_eq!(refusal(&cylinder, &settings, &edge), unsupported);
        assert_eq!(refusal(&cylinder, &zero_width, &edge), invalid);
        assert_eq!(refusal(&cylinder, &settings, &unplaced), unsupported);
    }
}

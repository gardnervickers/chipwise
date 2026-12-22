//! Finish horizontal faces with a fixed tool axis and independent allowances.

mod approach;
mod geometry;
mod openings;
mod ordering;

use approach::{RAMP_ANGLE, interior_runway};

use chipwise_stockview::PlaneFrame;
use chipwise_toolpath::OpId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, PassPoint},
    chart::StandardChart,
    link::{EntryStyle, FinishStockLimits, LinkOptions, StockLinking},
    pattern::{
        ChartPath, DirectionHint, FinishLink, LineDirection, ParallelLines, Pass, PassInfo,
        PassSection, Pattern, PatternCtx, SchedulingConstraints,
    },
    pipeline::{
        CancellationToken, CollisionResponse, FingerprintHasher, OpInput, PlanEnv, PlanError,
        PlanErrorKind, Projection, Stage,
    },
    select::{Target, clip_pattern_region, minimum_contact_length},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    FaceId, Point2, TriMesh, Vec2,
    plane2d::{BooleanOp, Containment, Contour2, OffsetOptions, Plane2dError, Region2, Seg2},
    tolerance::{ToleranceBudget, ToleranceStage},
};

/// Tool travel for a clockwise spindle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FloorDirection {
    /// Put the remaining material on the right.
    Climb,
    /// Put the remaining material on the left.
    Conventional,
}

/// How to treat fully enclosed openings in the selected floor outline.
/// Only `OverAndInto` can add modeled floor faces during target resolution.
#[derive(Debug, Default, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FloorOpeningMode {
    /// Allow the centre off the rim while the cutter flat still overlaps the floor.
    #[default]
    Overhang,
    /// Keep centres out of every opening.
    Keep,
    /// Bridge qualifying mouths at the selected height.
    Over {
        /// Largest inscribed diameter of a qualifying opening.
        max_width_mm: f64,
    },
    /// Bridge qualifying mouths and request their modeled floors.
    OverAndInto {
        /// Largest inscribed diameter of a qualifying opening.
        max_width_mm: f64,
    },
}

impl FloorOpeningMode {
    /// Explicit width filter, independent of cutter reach.
    pub fn max_width_mm(self) -> Option<f64> {
        match self {
            Self::Overhang | Self::Keep => None,
            Self::Over { max_width_mm } | Self::OverAndInto { max_width_mm } => Some(max_width_mm),
        }
    }
}

fn outline_options(tolerance: &ToleranceBudget) -> OffsetOptions {
    OffsetOptions {
        tolerance_mm: (tolerance.share(ToleranceStage::Tessellation) / 64.0).clamp(1.0e-7, 0.01),
    }
}

/// A selected flat in the operation chart. A single level may have
/// disconnected components or several adjacent faces.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FloorPlane {
    /// Faces with matching upward-facing triangles on this level.
    pub faces: BTreeSet<chipwise_geom::FaceId>,
    /// Modeled level, before floor stock.
    pub nominal_floor_z: f64,
    /// Requested tip height including floor stock.
    pub cut_z: f64,
    /// Axial leave when this plane differs from the inherited value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_allowance_mm: Option<f64>,
    /// A local cap width replaces the operation policy for this floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_width_mm: Option<f64>,
}

impl FloorPlane {
    /// A group cap replaces the operation policy for this plane and never
    /// selects another floor, even if other groups request lower faces.
    pub fn opening_mode(&self, inherited: FloorOpeningMode) -> FloorOpeningMode {
        match self.opening_width_mm {
            None => inherited,
            Some(max_width_mm) => FloorOpeningMode::Over { max_width_mm },
        }
    }
}

/// An exact set of selected faces sharing one machining objective.
pub struct FloorGroupAllowance {
    /// Complete face membership in the selected feature.
    pub faces: BTreeSet<FaceId>,
    /// Override the operation's axial leave for this feature.
    pub floor_allowance_mm: Option<f64>,
    /// Cap openings in this feature up to this width. Zero preserves them.
    pub opening_width_mm: Option<f64>,
}

/// Transient association of selected levels with their exact source triangles.
/// A plan or cache entry needs only the small plane descriptions. The local
/// mesh projections stay here for all retries within this planning attempt.
pub struct FloorResolution<'a> {
    mesh: &'a TriMesh,
    frame: PlaneFrame,
    tolerance: f64,
    target: Target,
    detect_z: Option<f64>,
    allowance: f64,
    geometry: geometry::Floors<'a>,
    levels: Vec<geometry::Level>,
    planes: Arc<[FloorPlane]>,
    grouped: bool,
}

impl<'a> FloorResolution<'a> {
    /// Match a selection to planes in the same mesh and chart as the chain.
    /// An empty result remains observable before generation reports it.
    pub fn resolve(
        mesh: &'a TriMesh,
        frame: PlaneFrame,
        tolerance: f64,
        target: &Target,
        detect_z: Option<f64>,
        allowance: f64,
        op: &OpId,
        cancellation: &CancellationToken,
    ) -> Result<Self, PlanError> {
        cancellation.check(op, Stage::Pattern)?;
        let geometry = geometry::Floors::new(mesh, frame.inverse());
        let levels = geometry.levels(op, cancellation, tolerance, target, detect_z)?;
        let planes = levels
            .iter()
            .map(|level| FloorPlane {
                faces: level
                    .triangles
                    .iter()
                    .map(|&index| mesh.face_of()[index])
                    .collect(),
                nominal_floor_z: level.z,
                cut_z: level.z + allowance,
                floor_allowance_mm: None,
                opening_width_mm: None,
            })
            .collect();
        Ok(Self {
            mesh,
            frame,
            tolerance,
            target: target.clone(),
            detect_z,
            allowance,
            geometry,
            levels,
            planes,
            grouped: false,
        })
    }

    /// Planes in descending chart Z, before the inclusive height filter.
    pub fn planes(&self) -> Arc<[FloorPlane]> {
        Arc::clone(&self.planes)
    }

    /// Bind the width decision once per unobstructed working aperture.
    /// The host returns the physical trim for an accepted mouth, None
    /// for an excluded mouth, or an error for an unresolved match.
    /// Both selecting deeper floors and generating centre regions consume
    /// the same result. Run after assigning groups.
    pub fn with_opening_limits(
        mut self,
        mode: FloorOpeningMode,
        height: Option<(f64, f64)>,
        tolerance: &ToleranceBudget,
        op: &OpId,
        cancel: &CancellationToken,
        mut qualifies: impl FnMut(&FloorPlane, &Contour2, f64) -> Result<Option<Contour2>, String>,
    ) -> Result<Self, PlanError> {
        let options = outline_options(tolerance);
        let unresolved = |message: String| {
            PlanError::new(
                op,
                Stage::Pattern,
                None,
                PlanErrorKind::ToleranceNotAchievable,
                format!("Could not resolve the floor opening. {message}"),
            )
        };
        let planar = |e: Plane2dError| unresolved(e.to_string());
        for (rim, plane) in self.levels.iter_mut().zip(self.planes.iter()) {
            let Some(max) = plane.opening_mode(mode).max_width_mm() else {
                continue;
            };
            if max <= 0. || height.is_some_and(|(lo, hi)| plane.cut_z < lo || plane.cut_z > hi) {
                continue;
            }
            cancel.check(op, Stage::Pattern)?;
            let outline = self
                .geometry
                .outline(&rim.triangles, options)
                .map_err(planar)?;
            let mut approved = Vec::new();
            for opening in openings::candidates(&self.geometry, rim, &outline, true, options)
                .map_err(planar)?
            {
                let [component] = opening.components() else {
                    return Err(unresolved("Expected one connected aperture.".into()));
                };
                let result = qualifies(plane, &component.outer, max);
                cancel.check(op, Stage::Pattern)?;
                if let Some(nominal) = result.map_err(unresolved)? {
                    approved.push(geometry::Aperture {
                        mask: opening,
                        nominal,
                    });
                }
            }
            rim.approved = Some((max, approved));
        }
        Ok(self)
    }

    /// Find complete modeled floor faces below the selected mouths. The
    /// caller incorporates these into its resolved target before planning.
    /// For a source-bound mouth, supply complete nominal exterior loops
    /// on the candidate lower face in this same chart.
    pub fn opening_floor_faces(
        &self,
        max_width_mm: f64,
        height: Option<(f64, f64)>,
        tolerance: &ToleranceBudget,
        op: &OpId,
        cancellation: &CancellationToken,
        exterior: impl FnMut(FaceId, f64) -> Result<Vec<Contour2>, String>,
    ) -> Result<BTreeSet<FaceId>, PlanError> {
        openings::floor_faces(
            self,
            max_width_mm,
            height,
            outline_options(tolerance),
            op,
            cancellation,
            exterior,
        )
    }

    /// Associate each recognized group with its own source triangles on one
    /// resolved level. Any other triangles retain the operation's settings.
    /// The host must protect retained axial stock with the resolved planes'
    /// face selections in the planning scene used by passes and links.
    pub fn with_groups(
        mut self,
        groups: &[FloorGroupAllowance],
        op: &OpId,
    ) -> Result<Self, PlanError> {
        if groups.is_empty() {
            return Ok(self);
        }
        let invalid = |message: &str| {
            PlanError::new(
                op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        if self.detect_z.is_some() || !matches!(self.target, Target::Faces(_)) {
            return Err(invalid(
                "Floor group settings require selected face groups.",
            ));
        }
        let mut by_face = BTreeMap::new();
        for (group_index, group) in groups.iter().enumerate() {
            let allowance = group.floor_allowance_mm.unwrap_or(self.allowance);
            if group.faces.is_empty()
                || !allowance.is_finite()
                || allowance < 0.0
                || group
                    .opening_width_mm
                    .is_some_and(|width| !width.is_finite() || width < 0.0)
            {
                return Err(invalid(
                    "Floor groups require faces and finite nonnegative allowances.",
                ));
            }
            let mut touching = self
                .planes
                .iter()
                .filter(|plane| !group.faces.is_disjoint(&plane.faces));
            if !touching
                .next()
                .is_some_and(|plane| group.faces.is_subset(&plane.faces))
                || touching.next().is_some()
            {
                return Err(invalid(
                    "A floor group does not resolve to one complete selected plane.",
                ));
            }
            for &face in &group.faces {
                if by_face
                    .insert(face, (group_index, allowance, group.opening_width_mm))
                    .is_some()
                {
                    return Err(invalid("A selected floor face belongs to multiple groups."));
                }
            }
        }
        if by_face
            .values()
            .all(|&(_, allowance, width)| allowance == self.allowance && width.is_none())
        {
            return Ok(self);
        }
        let mut levels = Vec::new();
        let mut planes = Vec::new();
        for level in self.levels {
            // Equal axial objectives share a footprint and avoid artificial
            // edges between touching faces. Explicit caps stay within their
            // assignment's own selected geometry.
            let mut partitions = BTreeMap::<_, _>::new();
            for index in level.triangles {
                let (allowance, changed_group, width) = by_face
                    .get(&self.mesh.face_of()[index])
                    .filter(|&&(_, allowance, width)| {
                        allowance != self.allowance || width.is_some()
                    })
                    .map_or(
                        (self.allowance, None, None),
                        |&(group, allowance, width)| (allowance, width.map(|_| group), width),
                    );
                let bits = |number: f64| if number == 0.0 { 0 } else { number.to_bits() };
                partitions
                    .entry((bits(allowance), changed_group, width.map(bits)))
                    .or_insert_with(Vec::new)
                    .push(index);
            }
            for ((bits, _, width), triangles) in partitions {
                let allowance = f64::from_bits(bits);
                let cut_z = level.z + allowance;
                if !cut_z.is_finite() {
                    return Err(invalid(
                        "The floor group allowance exceeds the supported height.",
                    ));
                }
                planes.push(FloorPlane {
                    faces: triangles
                        .iter()
                        .map(|&index| self.mesh.face_of()[index])
                        .collect(),
                    nominal_floor_z: level.z,
                    cut_z,
                    floor_allowance_mm: (allowance != self.allowance).then_some(allowance),
                    opening_width_mm: width.map(f64::from_bits),
                });
                levels.push(geometry::Level {
                    approved: None,
                    z: level.z,
                    triangles,
                });
            }
        }
        self.levels = levels;
        self.planes = planes.into();
        self.grouped = true;
        Ok(self)
    }
}

/// Interior finishing passes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FloorPattern {
    /// Successive insets of the tool-centre region.
    Offset {
        /// Run the inner insets first. The wall pass always runs last.
        inside_out: bool,
    },
    /// Parallel passes clipped to the tool-centre region.
    Parallel {
        /// Row direction in the setup plane, measured from positive X.
        /// `None` picks, per floor, the direction that needs the fewest
        /// rows, so passes run along the floor's length.
        angle_rad: Option<f64>,
        /// Alternate travel on successive rows.
        zigzag: bool,
    },
}

/// Horizontal finishing options in setup coordinates and millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorOptions {
    /// Separation between interior passes.
    pub stepover_mm: f64,
    /// Radial stock to leave against walls and islands.
    pub wall_allowance_mm: f64,
    /// Axial stock to leave over every selected floor plane.
    pub floor_allowance_mm: f64,
    /// Interior fill.
    pub pattern: FloorPattern,
    /// Include a separate boundary cleanup section after one-way parallel rows.
    /// Zigzag and offset patterns include boundary loops in their fill.
    pub boundary_cleanup: bool,
    /// Travel relative to the uncut side of the pass.
    pub direction: FloorDirection,
    /// Optional setup-local Z at which to detect flats.
    pub detect_z: Option<f64>,
    /// Centre travel at the selected height. Resolve any requested lower
    /// floors with `FloorResolution::opening_floor_faces` before planning.
    pub opening_mode: FloorOpeningMode,
}

/// Plan on a plane chart normal to the setup's fixed tool axis. Use zero
/// isotropic allowance in the pipeline and its part scene. This pattern
/// constructs exact-Z guides with independent radial and axial allowance.
pub struct FloorFinish<'a> {
    resolved: Option<(&'a FloorResolution<'a>, &'a [FloorPlane])>,
    options: FloorOptions,
    ramp_skin: Option<f64>,
}

impl<'a> FloorFinish<'a> {
    /// Construct a floor pattern. Validation occurs during planning.
    pub const fn new(options: FloorOptions) -> Self {
        Self {
            options,
            ramp_skin: None,
            resolved: None,
        }
    }

    /// Use the objective's tip planes with the matching source geometry.
    /// A changed mesh, frame, selection or level fails before indexing triangles.
    pub fn with_planes(
        mut self,
        source: &'a FloorResolution<'a>,
        planes: &'a [FloorPlane],
    ) -> Self {
        self.resolved = Some((source, planes));
        self
    }

    /// Require a ramp through remaining floor stock. A sloping approach
    /// may run back along a one-way row. Its stroke at depth is unchanged.
    /// The nominal skin sizes the search for a start inside the floor.
    /// The linker uses the actual stock and finish limits for acceptance.
    pub const fn with_ramp_entry(mut self, skin_mm: f64) -> Self {
        self.ramp_skin = Some(skin_mm);
        self
    }

    /// Check the stock left by earlier cuts and choose a compatible entry.
    /// `skin_mm` is the intended thickness to remove across the tool width,
    /// independent of the floor allowance that this pass leaves on the part.
    pub fn link_options(&self, max_depth_mm: f64, skin_mm: f64) -> LinkOptions {
        let ramp_angle = RAMP_ANGLE;
        let one_way = self.one_way();
        LinkOptions {
            schedule: chipwise_camcore::link::ScheduleOptions {
                allow_reseam: true,
                ..Default::default()
            },
            stock: chipwise_camcore::link::StockOptions {
                linking: StockLinking::OnDemand,
                finish: Some(FinishStockLimits {
                    max_depth_mm,
                    skin_mm,
                    max_width_mm: self.options.stepover_mm,
                }),
                local_clearance: true,
                ..Default::default()
            },
            transfers: chipwise_camcore::link::TransferOptions {
                // A loop along a wall that still carries its allowance starts
                // with a straight drop to the floor, not a spiral down the wall.
                drop_beside_stock_rim: if self.ramp_skin.is_some() { 0.0 } else { 1.0 },
                drop_approach_angle: (self.ramp_skin.is_none()
                    && matches!(self.options.pattern, FloorPattern::Parallel { .. }))
                .then_some(ramp_angle),
                min_lift_height: 0.25,
                lift_back_angle: Some(ramp_angle),
                // Stay on the floor from one row or loop to the next where the
                // way across is within the finish limits, up to ten row
                // spacings away.
                cutting_step_max_length: if one_way {
                    0.0
                } else {
                    finish_step_reach(self.options.stepover_mm)
                },
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                disable_fixture_ramps: one_way || self.ramp_skin.is_some(),
                local_ramp_starts: false,
                styles: if self.ramp_skin.is_some() {
                    let mut styles = vec![EntryStyle::FromOutsideStock { max_distance: 20.0 }];
                    if one_way {
                        styles.push(EntryStyle::RampBeforePass { ramp_angle });
                    }
                    styles.push(EntryStyle::RampThroughSkin { ramp_angle });
                    styles
                } else if one_way {
                    vec![
                        EntryStyle::FromOutsideStock { max_distance: 20.0 },
                        EntryStyle::RampBeforePass { ramp_angle },
                    ]
                } else {
                    // Come in from the side where a pass starts at an open
                    // edge. Ramp in place only where no open side reaches it.
                    vec![
                        EntryStyle::FromOutsideStock { max_distance: 20.0 },
                        EntryStyle::RampAlongPass { ramp_angle },
                        EntryStyle::RampFollowingPass { ramp_angle },
                    ]
                },
            },
            ..Default::default()
        }
    }

    fn generate_in_scene(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        scheduling: Option<SchedulingConstraints>,
    ) -> Result<Vec<Pass>, PlanError> {
        let options = self.options;
        if !(options.stepover_mm.is_finite()
            && options.stepover_mm > 0.0
            && [options.wall_allowance_mm, options.floor_allowance_mm]
                .into_iter()
                .all(|allowance| allowance.is_finite() && allowance >= 0.0)
            && options.detect_z.is_none_or(f64::is_finite)
            && self
                .ramp_skin
                .is_none_or(|skin| skin.is_finite() && skin >= 0.0)
            && options
                .opening_mode
                .max_width_mm()
                .is_none_or(|w| w.is_finite() && w >= 0.0))
        {
            return Err(invalid(
                ctx,
                "Enter a positive floor stepover, nonnegative allowances and a finite floor Z.",
            ));
        }
        let corner = match *ctx.cutter.shape() {
            CutterShape::Flat { .. } => 0.0,
            CutterShape::Bull {
                corner_radius,
                diameter,
            } if corner_radius < diameter / 2.0 => corner_radius,
            _ => {
                return Err(invalid(
                    ctx,
                    "Floor finishing requires a flat end mill or a bull-nose end mill with a flat bottom. Select a different cutter.",
                ));
            }
        };
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::UnsupportedChart,
                "Floor finishing requires a planar setup with a fixed tool axis.",
            ));
        };
        check_axis(ctx, job)?;
        if job.allowance != 0.0
            || !matches!(
                job.collision_response,
                CollisionResponse::Fail | CollisionResponse::Trim
            )
        {
            return Err(invalid(
                ctx,
                "Use the floor and wall allowances for this strategy and keep the programmed floor depth fixed.",
            ));
        }
        if job.selection().slope.is_some() {
            return Err(invalid(
                ctx,
                "Floor finishing cuts horizontal faces. Clear the slope filter and select the floors to finish.",
            ));
        }
        let geom_options = outline_options(ctx.tolerance);
        let local;
        let (source, planes) = if let Some((source, planes)) = self.resolved {
            if !std::ptr::eq(source.mesh, env.part)
                || source.frame != frame
                || source.tolerance != ctx.tolerance.total()
                || source.target != job.selection().target
                || source.detect_z != options.detect_z
                || source.allowance != options.floor_allowance_mm
                || source.planes.as_ref() != planes
            {
                return Err(invalid(
                    ctx,
                    "The resolved floors do not match this planning input.",
                ));
            }
            (source, planes)
        } else {
            local = FloorResolution::resolve(
                env.part,
                frame,
                ctx.tolerance.total(),
                &job.selection().target,
                options.detect_z,
                options.floor_allowance_mm,
                ctx.op,
                ctx.cancellation,
            )?;
            (&local, local.planes.as_ref())
        };
        if planes.is_empty() {
            return Err(empty(
                ctx,
                "No upward-facing horizontal floors match this selection and setup Z.",
            ));
        }
        let mut passes = Vec::new();
        let mut cleanup = Vec::new();
        let one_way = self.one_way();
        // Rows and offset loops carry on past open edges until the cutter is
        // clear of the face and the wall stock beside it, as a face toolpath
        // does, so the tool comes in from outside the part (#344). A
        // boundary cleanup follows the floor's own outline.
        let run_out = if options.boundary_cleanup {
            0.0
        } else {
            ctx.cutter.profile().max_radius() + options.wall_allowance_mm
        };
        check_group_separation(ctx, source, planes, options, geom_options)?;
        for (level, plane) in source.levels.iter().zip(planes) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let depth = plane.cut_z;
            if job
                .selection()
                .height
                .is_some_and(|(low, high)| !(low..=high).contains(&depth))
            {
                continue;
            }
            let areas = source.geometry.regions(
                ctx,
                level,
                depth,
                corner,
                options.wall_allowance_mm,
                plane.opening_mode(options.opening_mode),
                run_out,
                geom_options,
            )?;
            if areas.is_empty() {
                return Err(empty(
                    ctx,
                    format!(
                        "The floor at setup Z{depth:.3} mm has no room for the cutter at the requested allowances. Check tool diameter and access from above."
                    ),
                ));
            }
            let initial_count = passes.len() + cleanup.len();
            for (mut region, mut run_out) in areas {
                if let Some(explicit) = job.region {
                    region = combine(
                        ctx,
                        &region,
                        explicit,
                        BooleanOp::Intersection,
                        geom_options,
                    )?;
                    if let Some(grown) = &mut run_out {
                        *grown =
                            combine(ctx, grown, explicit, BooleanOp::Intersection, geom_options)?;
                    }
                }
                if region.components().is_empty() {
                    continue;
                }
                let (region, trace) = match clip_pattern_region(job, env, region, depth) {
                    Err(error) if error.kind == PlanErrorKind::RegionEmpty => continue,
                    result => result?,
                };
                // The run-out keeps to the same containment as the rows.
                let run_out = match run_out.map(|grown| clip_pattern_region(job, env, grown, depth))
                {
                    Some(Ok((grown, _))) => Some(grown),
                    Some(Err(error)) if error.kind != PlanErrorKind::RegionEmpty => {
                        return Err(error);
                    }
                    _ => None,
                };
                let level_ctx = PatternCtx {
                    region: Some(&region),
                    depth,
                    ..*ctx
                };
                if trace.is_empty() {
                    let start = passes.len();
                    let cleanup_start = cleanup.len();
                    self.fill_with_scheduling(
                        &level_ctx,
                        &region,
                        run_out.as_ref(),
                        geom_options,
                        scheduling,
                        &mut passes,
                    )?;
                    if one_way && options.boundary_cleanup {
                        contours(&level_ctx, &region, !self.climb(), &mut cleanup)?;
                    }
                    if let Some(skin) = self.ramp_skin {
                        for pass in passes[start..]
                            .iter_mut()
                            .chain(&mut cleanup[cleanup_start..])
                        {
                            if let Pass::Chart { info, path, .. } = pass
                                && let Some(first) = path.segments.first()
                            {
                                info.entry_runway =
                                    interior_runway(&level_ctx, &region, *first, skin)?;
                            }
                        }
                    }
                } else {
                    if one_way && !options.boundary_cleanup {
                        return Err(invalid(
                            ctx,
                            "On-boundary containment traces the boundary. Enable Boundary cleanup pass or choose a filled containment for one-way strokes.",
                        ));
                    }
                    let destination = if one_way { &mut cleanup } else { &mut passes };
                    for contour in trace {
                        let directed = if self.climb() {
                            contour
                        } else {
                            contour.reversed()
                        };
                        for &segment in directed.segments() {
                            for interval in region
                                .segment_intervals(segment)
                                .map_err(|error| planar(ctx, error))?
                            {
                                let segment = segment
                                    .subsegment(
                                        interval.start,
                                        interval.end,
                                        geom_options.tolerance_mm,
                                    )
                                    .map_err(|error| planar(ctx, error))?;
                                push(&level_ctx, destination, vec![segment], !self.climb())?;
                            }
                        }
                    }
                }
            }
            if plane.floor_allowance_mm.is_some() && passes.len() + cleanup.len() == initial_count {
                let faces = plane
                    .faces
                    .iter()
                    .map(|face| face.0.to_string())
                    .collect::<Vec<_>>();
                return Err(empty(
                    ctx,
                    format!(
                        "The selected floor group on faces {} has no cutting pass within the operation's containment and exclusions.",
                        faces.join(", ")
                    ),
                ));
            }
        }
        for mut pass in cleanup {
            let Pass::Chart { info, .. } = &mut pass else {
                unreachable!("floor cleanup passes are chart paths")
            };
            info.id =
                u32::try_from(passes.len()).map_err(|_| invalid(ctx, "Too many floor passes."))?;
            info.section = Some(PassSection::BoundaryCleanup);
            passes.push(pass);
        }
        if passes.is_empty() {
            return Err(empty(
                ctx,
                "No selected floor has room for this cutter and the requested allowances. Check containment or use a smaller end mill.",
            ));
        }
        Ok(passes)
    }

    fn climb(&self) -> bool {
        self.options.direction == FloorDirection::Climb
    }

    fn one_way(&self) -> bool {
        matches!(
            self.options.pattern,
            FloorPattern::Parallel { zigzag: false, .. }
        )
    }

    #[cfg(test)]
    fn fill(
        &self,
        ctx: &PatternCtx<'_>,
        region: &Region2,
        run_out: Option<&Region2>,
        options: OffsetOptions,
        passes: &mut Vec<Pass>,
    ) -> Result<(), PlanError> {
        self.fill_with_scheduling(ctx, region, run_out, options, None, passes)
    }

    fn fill_with_scheduling(
        &self,
        ctx: &PatternCtx<'_>,
        region: &Region2,
        run_out: Option<&Region2>,
        options: OffsetOptions,
        scheduling: Option<SchedulingConstraints>,
        passes: &mut Vec<Pass>,
    ) -> Result<(), PlanError> {
        // The pitch origin, automatic angle and first stroke belong to
        // each connected floor. A distant pick on the same plane must not
        // shift its rows. Offset loops instead inset the whole run-out,
        // which can connect neighbouring floors beyond their open edges.
        if matches!(self.options.pattern, FloorPattern::Parallel { .. })
            && region.components().len() > 1
        {
            for component in region.components() {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let contours = std::iter::once(component.outer.clone())
                    .chain(component.holes.iter().cloned())
                    .collect();
                let floor = Region2::from_contours(contours, options.tolerance_mm)
                    .map_err(|error| planar(ctx, error))?;
                let local = PatternCtx {
                    region: Some(&floor),
                    ..*ctx
                };
                self.fill_region(&local, &floor, run_out, options, scheduling, passes)?;
            }
            return Ok(());
        }
        self.fill_region(ctx, region, run_out, options, scheduling, passes)
    }

    fn fill_region(
        &self,
        ctx: &PatternCtx<'_>,
        region: &Region2,
        run_out: Option<&Region2>,
        options: OffsetOptions,
        scheduling: Option<SchedulingConstraints>,
        passes: &mut Vec<Pass>,
    ) -> Result<(), PlanError> {
        let first = passes.len();
        let stepover = self.options.stepover_mm;
        let mut across_rows = None;
        match self.options.pattern {
            FloorPattern::Parallel {
                angle_rad,
                zigzag: true,
            } => {
                let rows = |angle| ParallelLines {
                    angle,
                    stepover,
                    direction: LineDirection::Zigzag,
                    extend: 0.0,
                };
                let angle = match angle_rad {
                    Some(angle) => angle,
                    None => longest_row_angle(region, |angle| {
                        let rows = ParallelLines {
                            direction: LineDirection::OneWay,
                            ..rows(angle)
                        };
                        match rows.generate(ctx) {
                            Ok(rows) => Ok(rows.len()),
                            Err(error) if error.kind == PlanErrorKind::RegionEmpty => Ok(0),
                            Err(error) => Err(error),
                        }
                    })?,
                };
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                across_rows = Some(Vec2::new(-sin, cos));
                match rows(angle).generate(ctx) {
                    Ok(rows) => {
                        for row in rows {
                            let Pass::Chart { info, mut path, .. } = row else {
                                unreachable!("parallel lines are chart paths")
                            };
                            // A row runs on past open edges, as one-way
                            // rows do, so the tool comes in from outside
                            // the part (#344).
                            if let Some(grown) = run_out {
                                path.segments = carry_on(ctx, grown, path.segments)?;
                            }
                            if self.climb() {
                                path.segments.reverse();
                                for segment in &mut path.segments {
                                    *segment = segment.reversed();
                                }
                            }
                            push(
                                ctx,
                                passes,
                                path.segments,
                                self.climb() != (info.direction == DirectionHint::Reverse),
                            )?;
                        }
                    }
                    Err(error) if error.kind == PlanErrorKind::RegionEmpty => {}
                    Err(error) => return Err(error),
                }
            }
            FloorPattern::Parallel {
                angle_rad,
                zigzag: false,
            } => {
                let angle = match angle_rad {
                    Some(angle) => angle,
                    None => longest_row_angle(region, |angle| {
                        Ok(rows(ctx, region, run_out, angle, self.options, options)?
                            .pieces
                            .len())
                    })?,
                };
                let scan = rows(ctx, region, run_out, angle, self.options, options)?;
                for row in scan.pieces {
                    let mut segments = vec![row];
                    if let Some(grown) = run_out {
                        segments = carry_on(ctx, grown, segments)?;
                    }
                    if self.climb() {
                        segments.reverse();
                        for segment in &mut segments {
                            *segment = segment.reversed();
                        }
                    }
                    push(ctx, passes, segments, self.climb())?;
                }
                ordering::one_way(ctx, &mut passes[first..], &scan.ends, scan.tangent)?;
            }
            FloorPattern::Offset { inside_out } => {
                // Loops step in from past the open edges, so the outer ones
                // start outside the part; at walls the two outlines agree.
                let region = run_out.unwrap_or(region);
                let max_insets = (region.bounds().extent().min_element() / (2.0 * stepover)).ceil();
                if !max_insets.is_finite() || max_insets > 100_000.0 {
                    return Err(invalid(
                        ctx,
                        "Increase the floor stepover to generate fewer offset passes.",
                    ));
                }
                let mut insets = Vec::new();
                for inset in 1..=max_insets as u32 {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    let inner = region
                        .offset(-f64::from(inset) * stepover, options)
                        .map_err(|error| planar(ctx, error))?
                        .region;
                    if inner.components().is_empty() {
                        break;
                    }
                    insets.push(inner);
                }
                if inside_out {
                    insets.reverse();
                }
                for inset in insets {
                    contours(ctx, &inset, self.climb() != inside_out, passes)?;
                }
            }
        }
        if self.one_way() {
            return Ok(());
        }
        // Row ends can be beyond the face, inside the wall-cleared,
        // containment-clipped run-out. Use that same domain to order
        // neighbours and propose their steps to the linker. The perimeter
        // finish still follows the selected floor itself.
        let row_region = run_out.unwrap_or(region);
        let row_reach = finish_step_reach(stepover);
        let rows = if let Some(across) = across_rows {
            order_zigzag_rows(
                ctx,
                row_region,
                across,
                stepover,
                row_reach,
                scheduling,
                &mut passes[first..],
            )?;
            passes.len() - first
        } else {
            0
        };
        contours(ctx, region, !self.climb(), passes)?;
        let mut previous = None;
        for (i, pass) in passes[first..].iter_mut().enumerate() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let Pass::Chart { info, path, .. } = pass else {
                unreachable!("floor passes are chart paths");
            };
            if let Some((_, from)) = previous {
                // Start each loop next to the previous pass so the cutter
                // stays down instead of lifting and plunging onto the floor.
                path.segments = start_near(std::mem::take(&mut path.segments), from, options)
                    .map_err(|error| planar(ctx, error))?;
            }
            let lift = |p| {
                ctx.chart
                    .lift(p, ctx.depth)
                    .map(|sample| sample.point)
                    .map_err(|e| invalid(ctx, e.to_string()))
            };
            let to = path.segments[0].from();
            if let Some((id, from)) = previous
                && let Some(step) = finish_step(
                    if i < rows { row_region } else { region },
                    from,
                    to,
                    if i < rows
                        && across_rows.is_some_and(|across| next_row(from, to, across, stepover))
                    {
                        row_reach
                    } else {
                        2.0 * stepover
                    },
                    i < rows,
                )
            {
                info.finish_link = Some(FinishLink {
                    from: id,
                    start: lift(from)?,
                    via: matches!(step, Seg2::Arc { .. })
                        .then(|| lift(step.point_at(0.5)))
                        .transpose()?,
                    end: lift(to)?,
                });
            } else {
                // The approach to a loop is optional. Preserve the seam
                // separately so clipping can keep its whole connected cut.
                let closed = to == path.segments.last().unwrap().to();
                if let Some(grown) = run_out {
                    prefer_open_entry(region, grown, &mut path.segments, options)
                        .map_err(|error| planar(ctx, error))?;
                }
                if closed {
                    info.loop_seam = Some(lift(path.segments.last().unwrap().to())?);
                }
            }
            previous = Some((info.id, path.segments.last().unwrap().to()));
        }
        Ok(())
    }
}

/// Row direction that covers `region` with the fewest row pieces, as
/// `count` counts them at an angle: across a strip rather than along it.
/// Tries the setup axes and the direction of each component's longest
/// straight boundary edge; ties keep the earlier candidate, so X wins over Y.
fn longest_row_angle(
    region: &Region2,
    count: impl Fn(f64) -> Result<usize, PlanError>,
) -> Result<f64, PlanError> {
    let mut candidates = vec![0.0, std::f64::consts::FRAC_PI_2];
    for component in region.components() {
        let longest = component
            .outer
            .segments()
            .iter()
            .filter(|segment| matches!(segment, Seg2::Line { .. }))
            .max_by(|a, b| a.length().total_cmp(&b.length()));
        if let Some(edge) = longest {
            let d = edge.to() - edge.from();
            let angle = chipwise_trig::atan2(d.y, d.x).rem_euclid(std::f64::consts::PI);
            if candidates
                .iter()
                .all(|&known: &f64| (known - angle).abs() > 1.0e-6)
            {
                candidates.push(angle);
            }
        }
    }
    let mut best = (usize::MAX, 0.0);
    for angle in candidates {
        let count = count(angle)?;
        if count == 0 {
            continue;
        }
        if count < best.0 {
            best = (count, angle);
        }
    }
    Ok(best.1)
}

/// Row pieces across `floor` at `angle`, no more than `stepover` apart. The
/// first and last rows run on the floor's own edges, so the cutter reaches
/// the walls there; beside an edge that `run_out` carries on past, the
/// cutter already reaches over it from half a stepover in. Each piece runs
/// along `angle`.
struct Scan {
    pieces: Vec<Seg2>,
    // Preserve which strokes share a physical scan line after clipping.
    ends: Vec<usize>,
    tangent: Vec2,
}

fn rows(
    ctx: &PatternCtx<'_>,
    floor: &Region2,
    run_out: Option<&Region2>,
    angle: f64,
    settings: FloorOptions,
    options: OffsetOptions,
) -> Result<Scan, PlanError> {
    let stepover = settings.stepover_mm;
    let bounds = floor.bounds();
    let (sin, cos) = chipwise_trig::sin_cos(angle);
    let tangent = Point2::new(cos, sin) - Point2::ZERO;
    let mut scan = Scan {
        pieces: Vec::new(),
        ends: Vec::new(),
        tangent,
    };
    if bounds.is_empty() {
        return Ok(scan);
    }
    let across = tangent.perp();
    // How far the floor reaches each way across the rows. Arcs are sampled
    // finely enough that a row set on the extreme still meets the floor.
    let mut low = (f64::INFINITY, Point2::ZERO);
    let mut high = (f64::NEG_INFINITY, Point2::ZERO);
    for component in floor.components() {
        for segment in component.outer.segments() {
            let samples = if matches!(segment, Seg2::Line { .. }) {
                1
            } else {
                64
            };
            for sample in 0..=samples {
                let point = segment.point_at(f64::from(sample) / f64::from(samples));
                let offset = (point - Point2::ZERO).dot(across);
                if offset < low.0 {
                    low = (offset, point);
                }
                if offset > high.0 {
                    high = (offset, point);
                }
            }
        }
    }
    let inset = 4.0 * options.tolerance_mm;
    let open = |(_, point): (f64, Point2), outward: Vec2| {
        run_out.is_some_and(|grown| {
            grown.contains(point + outward * (0.5 * stepover), inset) == Containment::Inside
        })
    };
    let (open_low, open_high) = (open(low, -across), open(high, across));
    let (low, high) = (low.0 + inset, high.0 - inset);
    let first = if open_low { low + 0.5 * stepover } else { low };
    let last = if open_high {
        high - 0.5 * stepover
    } else {
        high
    };
    let offsets: Vec<f64> = if last <= first {
        vec![match (open_low, open_high) {
            (true, false) => high,
            (false, true) => low,
            _ => 0.5 * (low + high),
        }]
    } else {
        let count = ((last - first) / stepover).ceil() as usize + 1;
        let spacing = (last - first) / (count - 1) as f64;
        (0..count).map(|row| first + row as f64 * spacing).collect()
    };
    let middle = bounds.center() - Point2::ZERO;
    let reach = bounds.extent().length() + 1.0;
    let clipped = |offset: f64| -> Result<Vec<Seg2>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let centre = Point2::ZERO + across * offset + tangent * middle.dot(tangent);
        let line = Seg2::Line {
            from: centre - tangent * reach,
            to: centre + tangent * reach,
        };
        let mut pieces = Vec::new();
        for interval in floor
            .segment_intervals(line)
            .map_err(|error| planar(ctx, error))?
        {
            let from = line.point_at(interval.start);
            let to = line.point_at(interval.end);
            if from.distance(to) > inset {
                pieces.push(Seg2::Line { from, to });
            }
        }
        Ok(pieces)
    };
    let minimum = minimum_contact_length(ctx.tolerance);
    let usable = |row: &[Seg2]| row.iter().any(|s| s.length() >= minimum);
    for (index, &offset) in offsets.iter().enumerate() {
        let mut row = clipped(offset)?;
        // At an oblique extreme the entire stroke can lie within the
        // uncertainty of its endpoints. A cleanup already serves that
        // corner. Otherwise centre the pass in its half of the adjacent
        // spacing, leaving every resolvable stroke at its original offset.
        if !settings.boundary_cleanup && offsets.len() > 1 && !usable(&row) {
            let neighbor = if index == 0 && !open_low {
                Some(offsets[1])
            } else if index + 1 == offsets.len() && !open_high {
                Some(offsets[index - 1])
            } else {
                None
            };
            if let Some(next) = neighbor {
                let inside = clipped(offset + (next - offset) * 0.25)?;
                if usable(&inside) {
                    row = inside;
                }
            }
        }
        scan.pieces.extend(row);
        scan.ends.push(scan.pieces.len());
    }
    // Even with a cleanup, keep the requested row direction represented
    // when the only nominal rows both touch corners.
    if !usable(&scan.pieces) && offsets.len() > 1 {
        let middle = clipped(0.5 * (first + last))?;
        if usable(&middle) {
            scan.ends = vec![middle.len()];
            scan.pieces = middle;
        }
    }
    Ok(scan)
}

/// A straight row carried on along its line, both ways, as far as `grown`
/// holds it unbroken. Other rows are returned unchanged.
fn carry_on(
    ctx: &PatternCtx<'_>,
    grown: &Region2,
    segments: Vec<Seg2>,
) -> Result<Vec<Seg2>, PlanError> {
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return Ok(segments);
    };
    let (from, to) = (first.from(), last.to());
    let length = from.distance(to);
    if length <= 0.0
        || segments
            .iter()
            .any(|segment| !matches!(segment, Seg2::Line { .. }))
    {
        return Ok(segments);
    }
    let tangent = (to - from) / length;
    let reach = grown.bounds().extent().length() + length;
    let start = from - tangent * reach;
    let span = 2.0 * reach + length;
    let line = Seg2::Line {
        from: start,
        to: to + tangent * reach,
    };
    let middle = (reach + 0.5 * length) / span;
    let Some(interval) = grown
        .segment_intervals(line)
        .map_err(|error| planar(ctx, error))?
        .into_iter()
        .find(|interval| interval.start <= middle && middle <= interval.end)
    else {
        return Ok(segments);
    };
    // An end moves only where the run-out reaches past it: a closed floor's
    // row ends stay exactly where they were.
    let before = (reach - interval.start * span).max(0.0);
    let after = (interval.end * span - reach - length).max(0.0);
    if before <= MIN_RUN_OUT_MM && after <= MIN_RUN_OUT_MM {
        return Ok(segments);
    }
    Ok(vec![Seg2::Line {
        from: if before > MIN_RUN_OUT_MM {
            from - tangent * before
        } else {
            from
        },
        to: if after > MIN_RUN_OUT_MM {
            to + tangent * after
        } else {
            to
        },
    }])
}

/// The least run-out worth carrying a row on for, in mm.
const MIN_RUN_OUT_MM: f64 = 0.01;

/// Rotate a closed loop so it starts at its point closest to `near`,
/// splitting a straight segment there. Open paths are returned unchanged.
fn start_near(
    segments: Vec<Seg2>,
    near: Point2,
    options: OffsetOptions,
) -> Result<Vec<Seg2>, Plane2dError> {
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return Ok(segments);
    };
    if first.from().distance(last.to()) > options.tolerance_mm {
        return Ok(segments);
    }
    let Some((index, point)) = segments
        .iter()
        .map(|segment| match segment {
            Seg2::Line { .. } => segment.closest_point(near),
            Seg2::Arc { from, to, .. } => {
                if from.distance(near) <= to.distance(near) {
                    *from
                } else {
                    *to
                }
            }
        })
        .enumerate()
        .min_by(|a, b| a.1.distance(near).total_cmp(&b.1.distance(near)))
    else {
        return Ok(segments);
    };
    let segment = segments[index];
    let length = segment.length();
    let t = if length > 0.0 {
        segment.from().distance(point) / length
    } else {
        0.0
    };
    let split = length * t.min(1.0 - t) > options.tolerance_mm;
    let rotate = if !split && t > 0.5 { index + 1 } else { index };
    let mut rotated = Vec::with_capacity(segments.len() + 1);
    if split {
        rotated.push(segment.subsegment(t, 1.0, options.tolerance_mm)?);
        rotated.extend_from_slice(&segments[index + 1..]);
        rotated.extend_from_slice(&segments[..index]);
        rotated.push(segment.subsegment(0.0, t, options.tolerance_mm)?);
    } else {
        rotated.extend_from_slice(&segments[rotate % segments.len()..]);
        rotated.extend_from_slice(&segments[..rotate % segments.len()]);
    }
    Ok(rotated)
}

/// Offer the linker an inward tangent at an open edge. Only the linker
/// can establish whether the approach is clear of incoming stock and fixtures.
fn prefer_open_entry(
    floor: &Region2,
    grown: &Region2,
    segments: &mut Vec<Seg2>,
    options: OffsetOptions,
) -> Result<(), Plane2dError> {
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return Ok(());
    };
    if first.from().distance(last.to()) > options.tolerance_mm {
        return Ok(());
    }
    let reach = grown.bounds().extent().length();
    for (index, segment) in segments.iter().enumerate() {
        let from = segment.from();
        let ray = Seg2::Line {
            from,
            to: from - segment.tangent_at(0.0)?.get() * reach,
        };
        // A run-in must leave the floor immediately. Reaching another
        // opening by cutting across the interior would change the pattern.
        if floor.contains(ray.point_at(MIN_RUN_OUT_MM / reach), options.tolerance_mm)
            != Containment::Outside
        {
            continue;
        }
        // Stop at the first gap, even if another open region lies beyond it.
        let Some(span) = grown.segment_intervals(ray)?.into_iter().next() else {
            continue;
        };
        if span.start * reach > options.tolerance_mm || span.end * reach <= MIN_RUN_OUT_MM {
            continue;
        }
        let end = ray.point_at(span.end);
        if floor.contains(end, options.tolerance_mm) == Containment::Outside {
            segments.rotate_left(index);
            segments.insert(
                0,
                Seg2::Line {
                    from: end,
                    to: from,
                },
            );
            break;
        }
    }
    Ok(())
}

/// Shortest admissible connector from a bounded family. Try the chord
/// first. At a convex island, bow away from the obstacle, up to a quarter
/// turn. Test each complete arc against all clips and holes in the region.
fn finish_step(region: &Region2, from: Point2, to: Point2, max: f64, bend: bool) -> Option<Seg2> {
    let chord = Seg2::Line { from, to };
    if chord.length() <= 1e-9 || chord.length() > max {
        return None;
    }
    let inside = |seg| {
        region.segment_intervals(seg).is_ok_and(|intervals| {
        matches!(intervals.as_slice(), [whole] if whole.start == 0.0 && whole.end == 1.0)
    })
    };
    if inside(chord) {
        return Some(chord);
    }
    if bend {
        let delta = to - from;
        for scale in [0.125, 0.25, 0.5, 1.] {
            for sign in [1., -1.] {
                // Bulge is tan(sweep / 4).
                let b = sign * scale * (std::f64::consts::SQRT_2 - 1.);
                let center = from + delta * 0.5 + delta.perp() * (0.25 / b - 0.25 * b);
                let arc = Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw: b > 0.,
                };
                if arc.length() <= max && inside(arc) {
                    return Some(arc);
                }
            }
        }
    }
    None
}

// A sloping boundary can shift row ends farther along the feed direction
// than the row pitch. Use the same length bound to schedule and offer the
// step as the linker uses to check it against stock and the scene.
fn finish_step_reach(stepover: f64) -> f64 {
    10.0 * stepover
}

fn next_row(from: Point2, to: Point2, across: Vec2, stepover: f64) -> bool {
    // The scan emits a fixed lattice in the planar chart. A half-pitch
    // window classifies the next row even after clipping or extending its ends.
    let advance = (to - from).dot(across);
    (0.5 * stepover..1.5 * stepover).contains(&advance)
}

fn order_zigzag_rows(
    ctx: &PatternCtx<'_>,
    region: &Region2,
    across: Vec2,
    stepover: f64,
    reach: f64,
    scheduling: Option<SchedulingConstraints>,
    rows: &mut [Pass],
) -> Result<(), PlanError> {
    // Near islands, a row can have multiple pieces. Continue along the same
    // side when a short connector stays in the region. Preserve each row's
    // direction and keep wall passes after the fill.
    let endpoints: Vec<_> = rows
        .iter()
        .map(|row| match row {
            Pass::Chart { path, .. } => {
                (path.segments[0].from(), path.segments.last().unwrap().to())
            }
            _ => unreachable!("parallel lines are chart paths"),
        })
        .collect();
    let owners = match scheduling {
        Some(policy) if policy.cutting_step_reach_mm() > 0. => isolated_merge_owners(
            ctx,
            region,
            &endpoints,
            across,
            stepover,
            reach,
            policy.cutting_step_reach_mm(),
        )?,
        _ => BTreeMap::new(),
    };
    // Index starts by physical reach. The number of row pieces between
    // two neighbours in the original list depends on the number of islands.
    let cell = |p: Point2| {
        let key = |x: f64| (x / reach).floor() as i64;
        (key(p.x), key(p.y))
    };
    let mut starts = BTreeMap::new();
    for (i, &(start, _)) in endpoints.iter().enumerate() {
        starts
            .entry(cell(start))
            .or_insert_with(BTreeSet::new)
            .insert(i);
    }
    let mut pending: BTreeSet<_> = (0..rows.len()).collect();
    let mut previous: Option<usize> = None;
    let mut order = Vec::with_capacity(rows.len());
    while let Some(&first) = pending.first() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let next = previous
            .and_then(|i| {
                let from = endpoints[i].1;
                let (x, y) = cell(from);
                let mut best = None;
                let mut shortest = f64::INFINITY;
                for x in x.saturating_sub(1)..=x.saturating_add(1) {
                    for y in y.saturating_sub(1)..=y.saturating_add(1) {
                        let Some(indices) = starts.get(&(x, y)) else {
                            continue;
                        };
                        for &j in indices {
                            let to = endpoints[j].0;
                            if owners
                                .get(&j)
                                .is_none_or(|&owner| owner == i || !pending.contains(&owner))
                                && next_row(from, to, across, stepover)
                                && from.distance(to) <= shortest
                                && let Some(step) = finish_step(region, from, to, reach, true)
                                && (step.length(), j) < (shortest, best.unwrap_or(usize::MAX))
                            {
                                best = Some(j);
                                shortest = step.length();
                            }
                        }
                    }
                }
                best
            })
            .unwrap_or(first);
        starts
            .get_mut(&cell(endpoints[next].0))
            .unwrap()
            .remove(&next);
        pending.remove(&next);
        previous = Some(next);
        order.push(next);
    }
    permute_rows(rows, order);
    Ok(())
}

/// Reserve only components of the adjacent-row graph with several possible
/// predecessors and one successor. A predecessor that can feed a second
/// stroke makes all its destinations part of a mixed component.
fn isolated_merge_owners(
    ctx: &PatternCtx<'_>,
    region: &Region2,
    endpoints: &[(Point2, Point2)],
    across: Vec2,
    stepover: f64,
    reach: f64,
    cutting_reach: f64,
) -> Result<BTreeMap<usize, usize>, PlanError> {
    #[derive(Clone, Default)]
    struct Destination {
        predecessors: usize,
        mixed: bool,
        nearest: Option<(f64, usize)>,
    }

    let along = -across.perp();
    let mut boundaries = vec![0];
    for (index, &(start, _)) in endpoints.iter().enumerate().skip(1) {
        if (start - endpoints[*boundaries.last().unwrap()].0).dot(across) >= 0.5 * stepover {
            boundaries.push(index);
        }
    }
    boundaries.push(endpoints.len());

    let mut owners = BTreeMap::new();
    let mut starts = Vec::new();
    let mut destinations = Vec::new();
    let mut steps = Vec::new();
    for pair in boundaries.windows(3) {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let [first, next, end] = [pair[0], pair[1], pair[2]];
        if next - first < 2 || !next_row(endpoints[first].0, endpoints[next].0, across, stepover) {
            continue;
        }
        let origin = endpoints[next].0;
        starts.clear();
        starts.extend((next..end).map(|index| ((endpoints[index].0 - origin).dot(along), index)));
        starts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        destinations.clear();
        destinations.resize(end - next, Destination::default());

        for (index, &(_, from)) in endpoints.iter().enumerate().take(next).skip(first) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let position = (from - origin).dot(along);
            let low = starts.partition_point(|&(along, _)| along < position - reach);
            let high = starts.partition_point(|&(along, _)| along <= position + reach);
            steps.clear();
            for &(_, target) in &starts[low..high] {
                if let Some(step) = finish_step(region, from, endpoints[target].0, reach, true) {
                    steps.push((target, step.length()));
                }
            }
            for &(target, length) in &steps {
                let dest = &mut destinations[target - next];
                dest.mixed |= steps.len() > 1;
                dest.predecessors += 1;
                if length <= cutting_reach && dest.nearest.is_none_or(|best| (length, index) < best)
                {
                    dest.nearest = Some((length, index));
                }
            }
        }

        for (offset, dest) in destinations.iter().enumerate() {
            if !dest.mixed
                && dest.predecessors > 1
                && let Some((_, owner)) = dest.nearest
            {
                owners.insert(next + offset, owner);
            }
        }
    }
    Ok(owners)
}

fn permute_rows(rows: &mut [Pass], order: Vec<usize>) {
    if order.iter().copied().eq(0..rows.len()) {
        return;
    }
    let mut source = rows.to_vec();
    for (row, index) in rows.iter_mut().zip(order) {
        let id = row.info().id;
        std::mem::swap(row, &mut source[index]);
        let Pass::Chart { info, .. } = row else {
            unreachable!("parallel lines are chart paths");
        };
        info.id = id;
    }
}

impl Pattern for FloorFinish<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/floor-finish/17");
        if let Some(skin) = self.ramp_skin {
            h.write_str("ramp-entry");
            h.write_f64(skin);
        }
        let options = self.options;
        h.write_f64(options.stepover_mm);
        h.write_f64(options.wall_allowance_mm);
        h.write_f64(options.floor_allowance_mm);
        if let Some((source, planes)) = self.resolved {
            if source.grouped {
                h.write_str("feature-group-allowances");
                h.write_value(&planes);
            }
            // Nominal trims can differ between sources that tessellate
            // to the same working mesh. Only qualified masks affect cuts.
            for (i, level) in source.levels.iter().enumerate() {
                if let Some(approved) = &level.approved {
                    h.write_str("qualified-apertures");
                    h.write_value(&(i, approved));
                }
            }
        }
        h.write_value(&options.detect_z);
        h.write_value(&options.boundary_cleanup);
        h.write_value(&options.opening_mode);
        h.write_str(match options.direction {
            FloorDirection::Climb => "climb",
            FloorDirection::Conventional => "conventional",
        });
        match options.pattern {
            FloorPattern::Offset { inside_out } => {
                h.write_str("offset");
                h.write_value(&inside_out);
            }
            FloorPattern::Parallel { angle_rad, zigzag } => {
                h.write_str("parallel");
                match angle_rad {
                    Some(angle) => h.write_f64(angle),
                    None => h.write_str("longest-rows"),
                }
                h.write_value(&zigzag);
            }
        }
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(invalid(
            ctx,
            "Floor finishing needs the part geometry and a setup. Run it through the CAM planning pipeline.",
        ))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        scheduling: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        Some(self.generate_in_scene(ctx, job, env, scheduling))
    }
}

pub(crate) fn check_axis(ctx: &PatternCtx<'_>, job: &OpInput<'_>) -> Result<(), PlanError> {
    let point = ctx
        .chart
        .lift(Point2::ZERO, 0.0)
        .map_err(|error| invalid(ctx, error.to_string()))?;
    let axis = job
        .policy
        .try_axis(
            &PassPoint {
                guide: point.point,
                guide_parameter: 0.0,
                pass: PassInfo::cut(0, 0.0),
                previous_axis: None,
                tip: None,
                chart_point: Some(Point2::ZERO),
                chart_normal: point.normal,
                feed_direction: ctx
                    .chart
                    .lift_tangent(Point2::ZERO, 0.0, chipwise_geom::Unit2::X)
                    .map_err(|error| invalid(ctx, error.to_string()))?,
                contact_normal: None,
            },
            &AxisCtx {
                cutter: ctx.cutter,
                tolerance: ctx.tolerance,
                env: None,
            },
        )
        .map_err(|error| invalid(ctx, error.to_string()))?;
    if !job.policy.is_constant()
        || axis.freedom != AxisFreedom::Exact
        || axis.desired.angle_to(&point.normal) > 1.0e-10
    {
        return Err(invalid(
            ctx,
            "Align the fixed cutter axis with setup Z for finishing.",
        ));
    }
    Ok(())
}

fn combine(
    ctx: &PatternCtx<'_>,
    a: &Region2,
    b: &Region2,
    op: BooleanOp,
    options: OffsetOptions,
) -> Result<Region2, PlanError> {
    a.boolean(b, op, options)
        .map(|result| result.region)
        .map_err(|error| planar(ctx, error))
}

fn contours(
    ctx: &PatternCtx<'_>,
    region: &Region2,
    reverse: bool,
    passes: &mut Vec<Pass>,
) -> Result<(), PlanError> {
    for component in region.components() {
        for contour in std::iter::once(&component.outer).chain(&component.holes) {
            let segments = if reverse {
                contour
                    .segments()
                    .iter()
                    .rev()
                    .map(|segment| segment.reversed())
                    .collect()
            } else {
                contour.segments().to_vec()
            };
            push(ctx, passes, segments, reverse)?;
        }
    }
    Ok(())
}

fn push(
    ctx: &PatternCtx<'_>,
    passes: &mut Vec<Pass>,
    segments: Vec<Seg2>,
    reverse: bool,
) -> Result<(), PlanError> {
    let id = u32::try_from(passes.len()).map_err(|_| invalid(ctx, "Too many floor passes."))?;
    let mut info = PassInfo::cut(id, ctx.depth);
    if reverse {
        info.direction = DirectionHint::Reverse;
    }
    passes.push(Pass::Chart {
        info,
        path: ChartPath::new(segments),
        projection: Some(Projection::CheckOnlyAnalytic),
    });
    Ok(())
}

fn invalid(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        message,
    )
}

fn empty(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::RegionEmpty,
        message,
    )
}

fn planar(ctx: &PatternCtx<'_>, error: Plane2dError) -> PlanError {
    planar_at(ctx, "floor tool-centre region", error)
}

fn planar_at(ctx: &PatternCtx<'_>, subject: &str, error: Plane2dError) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::ToleranceNotAchievable,
        format!("Could not construct the {subject}. {error}"),
    )
}

fn check_group_separation(
    ctx: &PatternCtx<'_>,
    source: &FloorResolution<'_>,
    planes: &[FloorPlane],
    options: FloorOptions,
    geometric: OffsetOptions,
) -> Result<(), PlanError> {
    if !source.grouped {
        return Ok(());
    }
    let radius = ctx.cutter.profile().max_radius();
    let reach = 3.0 * radius + options.wall_allowance_mm + 8.0 * geometric.tolerance_mm;
    let bound_for = |index: usize| source.geometry.bounds(&source.levels[index]);
    for (index, plane) in planes.iter().enumerate() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        for (offset, other) in planes[index + 1..].iter().enumerate() {
            // Members of the same resolved level use exactly the same Z.
            if plane.nominal_floor_z != other.nominal_floor_z {
                break;
            }
            if plane.cut_z == other.cut_z {
                continue;
            }
            // Allow for closing small openings, open-edge run-out, the
            // cutting edge and construction tolerance. A continuous flat
            // cannot acquire a new free edge merely by partitioning picks.
            if !reach.is_finite()
                || bound_for(index)
                    .expanded(reach)
                    .intersects(&bound_for(index + offset + 1))
            {
                return Err(invalid(
                    ctx,
                    "Selected floor groups are too close for independent allowances with this cutter.",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::chart::PlaneChart;
    use chipwise_cutter::Cutter;
    use chipwise_geom::{Point3, Rigid, glam::DQuat, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;

    use super::*;

    #[test]
    fn grouped_floors_keep_each_planes_cut_height_and_refuse_touching_splits() {
        use chipwise_geom::{FaceInfo, SurfaceHint};

        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let op = OpId("grouped-floor-coupon".into());
        let tool = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 8.0).unwrap();
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: None,
            cutter: &tool,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let options = FloorOptions {
            stepover_mm: 1.0,
            wall_allowance_mm: 0.0,
            floor_allowance_mm: 0.1,
            pattern: FloorPattern::Offset { inside_out: false },
            boundary_cleanup: false,
            direction: FloorDirection::Climb,
            detect_z: None,
            opening_mode: FloorOpeningMode::Keep,
        };
        let group = FloorGroupAllowance {
            faces: [FaceId(1)].into(),
            floor_allowance_mm: Some(0.4),
            opening_width_mm: None,
        };
        for (gap, second_z, acceptable) in [(18., 0., true), (0., 0., false), (0., -2., true)] {
            let (mut vertices, mut triangles, mut face_of) = (Vec::new(), Vec::new(), Vec::new());
            for (id, x, z) in [(0u32, 0., 0.), (1, 4. + gap, second_z)] {
                let start = vertices.len() as u32;
                vertices.extend([
                    Point3::new(x, 0., z),
                    Point3::new(x + 4., 0., z),
                    Point3::new(x + 4., 4., z),
                    Point3::new(x, 4., z),
                ]);
                triangles.extend([[start, start + 1, start + 2], [start, start + 2, start + 3]]);
                face_of.extend([FaceId(id); 2]);
            }
            let mesh = TriMesh::new(
                vertices,
                triangles,
                face_of,
                (0..2)
                    .map(|id| FaceInfo {
                        id: FaceId(id),
                        hint: SurfaceHint::Freeform,
                    })
                    .collect(),
                Default::default(),
            )
            .unwrap();
            let target = Target::Faces(vec![FaceId(0), FaceId(1)]);
            let make = || {
                FloorResolution::resolve(
                    &mesh,
                    frame,
                    ctx.tolerance.total(),
                    &target,
                    None,
                    options.floor_allowance_mm,
                    &op,
                    ctx.cancellation,
                )
                .unwrap()
            };
            let baseline = make().planes();
            let equal = make()
                .with_groups(
                    &[FloorGroupAllowance {
                        faces: group.faces.clone(),
                        floor_allowance_mm: Some(options.floor_allowance_mm),
                        opening_width_mm: None,
                    }],
                    &op,
                )
                .unwrap();
            assert_eq!(equal.planes(), baseline);
            if gap > 0.0 && second_z == 0.0 {
                let changed = make()
                    .with_groups(
                        &[
                            FloorGroupAllowance {
                                faces: [FaceId(0)].into(),
                                floor_allowance_mm: group.floor_allowance_mm,
                                opening_width_mm: None,
                            },
                            FloorGroupAllowance {
                                faces: [FaceId(1)].into(),
                                floor_allowance_mm: group.floor_allowance_mm,
                                opening_width_mm: None,
                            },
                        ],
                        &op,
                    )
                    .unwrap();
                let planes = changed.planes();
                assert_eq!(planes.len(), 1);
                assert_eq!(planes[0].faces, [FaceId(0), FaceId(1)].into());
                assert_eq!(planes[0].cut_z, 0.4);
            }

            assert!(
                make()
                    .with_groups(
                        &[FloorGroupAllowance {
                            faces: [FaceId(2)].into(),
                            floor_allowance_mm: Some(0.4),
                            opening_width_mm: None,
                        }],
                        &op
                    )
                    .is_err()
            );
            let resolved = make()
                .with_groups(std::slice::from_ref(&group), &op)
                .unwrap();
            let planes = resolved.planes();
            assert_eq!(planes.len(), 2);
            for plane in planes.iter() {
                let overridden = plane.faces.contains(&FaceId(1));
                assert_eq!(plane.faces, [FaceId(u32::from(overridden))].into());
                assert_eq!(plane.cut_z, if overridden { second_z + 0.4 } else { 0.1 });
            }
            assert_eq!(
                check_group_separation(&ctx, &resolved, &planes, options, OffsetOptions::default())
                    .is_ok(),
                acceptable,
            );
        }
    }

    #[test]
    fn a_bend_around_an_island_must_fit_the_entire_strip() {
        let center = Point2::new(1.5, -2.75);
        let disc = Region2::circle(center, 5.).unwrap();
        let cut = |radius| {
            Region2::circle(center, radius)
                .unwrap()
                .boolean(&disc, BooleanOp::Difference, OffsetOptions::default())
                .unwrap()
                .region
        };
        // On a circle of radius 5, points at (4,+/-3) are separated by a
        // chord of length 6. Reversing or rotating the stroke must not
        // change the side the connector takes.
        for normal in [Vec2::X, Vec2::new(-0.8, 0.6)] {
            let pair = [1., -1.].map(|side| center + normal * 4. + normal.perp() * (side * 3.));
            for [a, b] in [pair, [pair[1], pair[0]]] {
                assert!(finish_step(&cut(6.), a, b, 8., false).is_none());
                let step = finish_step(&cut(6.), a, b, 8., true).unwrap();
                assert!(matches!(step, Seg2::Arc { .. }));
                for i in 0..=100 {
                    let radius = step.point_at(i as f64 / 100.).distance(center);
                    assert!((5. - 1e-8..=6. + 1e-8).contains(&radius));
                }
                assert!(finish_step(&cut(6.), a, b, 6., true).is_none());
                assert!(finish_step(&cut(5.1), a, b, 8., true).is_none());
                assert_eq!(
                    finish_step(&disc, a, b, 8., true),
                    Some(Seg2::Line { from: a, to: b })
                );
            }
        }
    }

    /// A floor's wall loop runs beside a wall that still carries its
    /// allowance, where no start is open air below the top of the stock.
    /// Without the linker's fed drop it is entered by a ramp along itself
    /// from the top: four turns round a 23 mm deep pocket of the Manifold
    /// sample. The drop itself is covered by the linker's coupon
    /// `a_start_beside_a_wall_is_entered_by_a_fed_drop`.
    #[test]
    fn every_floor_pattern_allows_the_drop_beside_a_wall() {
        for pattern in [
            FloorPattern::Offset { inside_out: true },
            FloorPattern::Offset { inside_out: false },
            FloorPattern::Parallel {
                angle_rad: None,
                zigzag: true,
            },
            FloorPattern::Parallel {
                angle_rad: None,
                zigzag: false,
            },
        ] {
            let links = FloorFinish::new(FloorOptions {
                stepover_mm: 2.0,
                wall_allowance_mm: 0.0,
                floor_allowance_mm: 0.0,
                pattern,
                boundary_cleanup: false,
                direction: FloorDirection::Climb,
                detect_z: None,
                opening_mode: FloorOpeningMode::Keep,
            })
            .link_options(0.3, 0.3);
            assert!(links.transfers.drop_beside_stock_rim > 0.0, "{pattern:?}");
        }
    }

    /// Two 1.15 mm strips of tool-centre area at the outer edges of a 20 mm
    /// part, each with a wall on its inner side, as a 12 mm cutter sees the
    /// side lands of a thermistor mount. Rows set across the whole width at
    /// a 7.2 mm stepover missed both strips, and rows across the strips
    /// started at the walls, so a one-way finish had no way in from outside.
    /// Each strip now gets one row along it, on its wall side, run out past
    /// both ends of the part until the cutter is clear of it.
    #[test]
    fn narrow_open_lands_get_a_row_each_run_out_past_the_part() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 12.0 }, 20.0).unwrap();
        let op = OpId("test-floor-lands".into());
        let budget = ToleranceBudget::finishing();
        let cancellation = Default::default();
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: -0.4,
            cancellation: &cancellation,
        };
        let options = OffsetOptions::default();
        let two = |[a, b]: [(f64, f64, f64, f64); 2]| {
            let [a, b] = [a, b].map(|(x0, y0, x1, y1)| {
                Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap()
            });
            combine(&ctx, &a, &b, BooleanOp::Union, options).unwrap()
        };
        let region = two([(2.0, 2.0, 3.15, 22.0), (20.85, 2.0, 22.0, 22.0)]);
        let grown = two([(-4.3, -4.3, 3.15, 28.3), (20.85, -4.3, 28.3, 28.3)]);
        let ctx = PatternCtx {
            region: Some(&region),
            ..ctx
        };
        let mut passes = Vec::new();
        FloorFinish::new(FloorOptions {
            stepover_mm: 7.2,
            wall_allowance_mm: 0.3,
            floor_allowance_mm: 0.0,
            pattern: FloorPattern::Parallel {
                angle_rad: None,
                zigzag: false,
            },
            boundary_cleanup: false,
            direction: FloorDirection::Climb,
            detect_z: None,
            opening_mode: FloorOpeningMode::Keep,
        })
        .fill(&ctx, &region, Some(&grown), options, &mut passes)
        .unwrap();
        let rows: Vec<_> = passes
            .iter()
            .map(|pass| {
                let Pass::Chart { path, .. } = pass else {
                    panic!("expected chart pass")
                };
                let [Seg2::Line { from, to }] = path.segments.as_slice() else {
                    panic!("expected one straight row: {:?}", path.segments)
                };
                (*from, *to)
            })
            .collect();
        assert_eq!(rows.len(), 2, "{rows:?}");
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        for ((from, to), wall_side) in rows.into_iter().zip([3.15, 20.85]) {
            assert!(
                near(from.x, wall_side) && near(to.x, wall_side),
                "{from:?} {to:?}"
            );
            let (low, high) = (from.y.min(to.y), from.y.max(to.y));
            assert!(near(low, -4.3) && near(high, 28.3), "{from:?} {to:?}");
        }
    }

    /// A floor open at both ends of a slot, between two walls: zigzag rows
    /// run out past the open ends and offset loops start out there, so the
    /// tool comes down outside the part (#344).
    #[test]
    fn zigzag_rows_and_offset_loops_run_out_past_open_ends() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 6.0 }, 20.0).unwrap();
        let op = OpId("test-floor-open-ends".into());
        let budget = ToleranceBudget::finishing();
        let cancellation = Default::default();
        // Tool centres on a 30 x 20 floor between walls along X; the run-out
        // reaches a radius and the allowance past each open end.
        let region = Region2::rectangle(Point2::new(0.0, 3.0), Point2::new(30.0, 17.0)).unwrap();
        let grown = Region2::rectangle(Point2::new(-3.3, 3.0), Point2::new(33.3, 17.0)).unwrap();
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: Some(&region),
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: -0.4,
            cancellation: &cancellation,
        };
        let fill = |pattern| {
            let mut passes = Vec::new();
            FloorFinish::new(FloorOptions {
                stepover_mm: 2.0,
                wall_allowance_mm: 0.3,
                floor_allowance_mm: 0.0,
                pattern,
                boundary_cleanup: false,
                direction: FloorDirection::Climb,
                detect_z: None,
                opening_mode: FloorOpeningMode::Keep,
            })
            .fill(
                &ctx,
                &region,
                Some(&grown),
                OffsetOptions::default(),
                &mut passes,
            )
            .unwrap();
            passes
                .iter()
                .map(|pass| {
                    let Pass::Chart { path, .. } = pass else {
                        panic!("expected chart pass")
                    };
                    path.segments
                        .iter()
                        .flat_map(|segment| [segment.from().x, segment.to().x])
                        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], x| {
                            [low.min(x), high.max(x)]
                        })
                })
                .collect::<Vec<_>>()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        let zigzag = fill(FloorPattern::Parallel {
            angle_rad: Some(0.0),
            zigzag: true,
        });
        // Every row but the closing wall loop runs end to end of the run-out.
        let rows = &zigzag[..zigzag.len() - 1];
        assert!(rows.len() >= 2, "{zigzag:?}");
        for [low, high] in rows {
            assert!(near(*low, -3.3) && near(*high, 33.3), "{zigzag:?}");
        }
        let offset = fill(FloorPattern::Offset { inside_out: false });
        let [low, high] = offset[0];
        assert!(low < 0.0 && high > 30.0, "{offset:?}");
    }

    #[test]
    fn zigzag_advances_one_row_at_a_time_between_oblique_walls() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 8.0).unwrap();
        // On the sheared strip (3, 3), a two-row jump to the start of
        // a same-direction stroke is shorter than following the wall
        // to the next row. Link length must not choose that traversal.
        for (left_slope, right_slope, width, count) in [(0.0, 4.0, 10.0, 8), (3.0, 3.0, 8.0, 12)] {
            let height = f64::from(count);
            let wall = chipwise_geom::plane2d::Contour2::from_bulges(
                &[
                    [0., 0., 0.],
                    [width, 0., 0.],
                    [width + right_slope * height, height, 0.],
                    [left_slope * height, height, 0.],
                ],
                true,
                0.,
            )
            .unwrap();
            let region = Region2::from_contours(vec![wall], 0.).unwrap();
            let ctx = PatternCtx {
                op: &OpId("oblique-walls".into()),
                chart: &chart,
                region: Some(&region),
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: -3.0,
                cancellation: &Default::default(),
            };
            for direction in [FloorDirection::Climb, FloorDirection::Conventional] {
                let pattern = FloorFinish::new(FloorOptions {
                    stepover_mm: 1.,
                    wall_allowance_mm: 0.,
                    floor_allowance_mm: 0.,
                    pattern: FloorPattern::Parallel {
                        angle_rad: Some(0.),
                        zigzag: true,
                    },
                    boundary_cleanup: false,
                    direction,
                    detect_z: None,
                    opening_mode: FloorOpeningMode::Keep,
                });
                let mut passes = Vec::new();
                pattern
                    .fill(&ctx, &region, None, OffsetOptions::default(), &mut passes)
                    .unwrap();
                let count = count as usize;
                assert_eq!(passes.len(), count + 1);
                for (index, pass) in passes[..count].iter().enumerate() {
                    let Pass::Chart { info, path, .. } = pass else {
                        unreachable!()
                    };
                    let y = index as f64 + 0.5;
                    let left = Point2::new(left_slope * y, y);
                    let right = Point2::new(width + right_slope * y, y);
                    let (from, to, slope) =
                        if (index % 2 == 0) == (direction == FloorDirection::Climb) {
                            (right, left, right_slope)
                        } else {
                            (left, right, left_slope)
                        };
                    let [
                        Seg2::Line {
                            from: actual_from,
                            to: actual_to,
                        },
                    ] = path.segments.as_slice()
                    else {
                        panic!("expected one directed row")
                    };
                    assert!(actual_from.distance(from) < 1e-9 && actual_to.distance(to) < 1e-9);
                    if index > 0 {
                        let link = info.finish_link.expect("join from the preceding row");
                        assert_eq!(link.from, index as u32 - 1);
                        assert!(link.end.distance(Point3::new(from.x, from.y, ctx.depth)) < 1e-9);
                        assert!(link.via.is_none());
                        assert!(
                            (link.start.distance(link.end) - chipwise_trig::hypot(slope, 1.)).abs()
                                < 1e-9
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_isolated_merge_is_independent_of_distant_and_mixed_pieces() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 1.0 }, 8.).unwrap();
        let ctx = PatternCtx {
            op: &OpId("merge".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.,
            cancellation: &Default::default(),
        };
        let region = Region2::rectangle(Point2::new(-5., -1.), Point2::new(5., 2.)).unwrap();
        let remote = Region2::rectangle(Point2::new(29., -1.), Point2::new(35., 2.)).unwrap();
        let combined = combine(
            &ctx,
            &region,
            &remote,
            BooleanOp::Union,
            OffsetOptions::default(),
        )
        .unwrap();
        let endpoints = |rows: &[[f64; 3]]| {
            rows.iter()
                .map(|&[y, start, end]| (Point2::new(start, y), Point2::new(end, y)))
                .collect::<Vec<_>>()
        };
        let ends = endpoints(&[[0., -4., -3.], [0., 1., 2.], [1., 0., -4.]]);
        let with_remote = endpoints(&[
            [0., -4., -3.],
            [0., 1., 2.],
            [0., 31., 32.],
            [1., 0., -4.],
            [1., 32., 31.],
        ]);
        let cap = ends[1].1.distance(ends[2].0);
        let owners = |region, endpoints: &[(Point2, Point2)], cap| {
            isolated_merge_owners(&ctx, region, endpoints, Vec2::Y, 1., 4., cap).unwrap()
        };
        assert!(owners(&region, &ends, cap.next_down()).is_empty());
        assert_eq!(owners(&region, &ends, cap), BTreeMap::from([(2, 1)]));
        assert_eq!(
            owners(&combined, &with_remote, cap),
            BTreeMap::from([(3, 1)])
        );

        // The right predecessor can feed either successor. Reserving the
        // first successor for it would consume the only way to the second.
        let mixed = endpoints(&[[0., -4., -3.], [0., 1., 2.], [1., 0., -4.], [1., 4., 3.]]);
        assert!(owners(&region, &mixed, 4.).is_empty());
    }

    #[test]
    fn split_rows_keep_to_the_same_side_of_an_island_through_the_run_out() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 14.0).unwrap();
        let ring = |width: f64| {
            let corners = |size: f64| {
                Region2::rectangle(Point2::splat(-size), Point2::splat(size))
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone()
            };
            Region2::from_contours(vec![corners(width), corners(9.)], 0.).unwrap()
        };
        let floor = ring(12.);
        let allowed = ring(14.);
        let ctx = PatternCtx {
            op: &OpId("open-frame".into()),
            chart: &chart,
            region: Some(&floor),
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: -2.,
            cancellation: &Default::default(),
        };
        for (angle, along, across) in [
            (0., Vec2::X, Vec2::Y),
            (std::f64::consts::FRAC_PI_2, Vec2::Y, -Vec2::X),
        ] {
            for direction in [FloorDirection::Climb, FloorDirection::Conventional] {
                let mut passes = Vec::new();
                FloorFinish::new(FloorOptions {
                    stepover_mm: 1.,
                    wall_allowance_mm: 0.,
                    floor_allowance_mm: 0.,
                    pattern: FloorPattern::Parallel {
                        angle_rad: Some(angle),
                        zigzag: true,
                    },
                    boundary_cleanup: false,
                    direction,
                    detect_z: None,
                    opening_mode: FloorOpeningMode::Keep,
                })
                .fill(
                    &ctx,
                    &floor,
                    Some(&allowed),
                    OffsetOptions::default(),
                    &mut passes,
                )
                .unwrap();
                // Each split scanline has two pieces, one on each side. There
                // should be only a bounded number of transfers between sides.
                let mut sides = Vec::new();
                let mut joins = 0;
                for pass in &passes {
                    let Pass::Chart { info, path, .. } = pass else {
                        unreachable!()
                    };
                    if let [seg] = path.segments.as_slice()
                        && seg.from().dot(across).abs() < 9.
                    {
                        let side = seg.from().dot(along).signum();
                        assert_eq!(side, seg.to().dot(along).signum());
                        sides.push(side);
                        if let Some(link) = info.finish_link {
                            assert_eq!((link.end - link.start).truncate().dot(across), 1.);
                            joins += 1;
                        }
                    }
                }
                assert_eq!(sides.len(), 36);
                let transfers = sides.windows(2).filter(|p| p[0] != p[1]).count();
                assert!(transfers <= 2, "{transfers} side changes for {direction:?}");
                assert!(
                    joins >= 33,
                    "only {joins} short connections for {direction:?}"
                );
            }
        }
    }

    #[test]
    fn independent_floor_loops_enter_from_the_open_side_in_either_direction() {
        let options = OffsetOptions::default();
        // A single loop fits. Reversing offset order cannot change its entry.
        for (width, height, beyond, inward) in [
            (28., 6., Point2::new(-3., 0.), Vec2::X),
            (4., 19., Point2::new(0., 2.), -Vec2::Y),
        ] {
            let high = Point2::new(width, height);
            let floor = Region2::rectangle(Point2::ZERO, high).unwrap();
            let grown =
                Region2::rectangle(beyond.min(Point2::ZERO), high + beyond.max(Point2::ZERO))
                    .unwrap();
            let mut edges = floor.components()[0].outer.segments().to_vec();
            for _ in 0..2 {
                // Deliberately start on the blind end.
                let blind = edges
                    .iter()
                    .position(|s| s.tangent_at(0.).unwrap().get().dot(inward) < -0.99)
                    .unwrap();
                edges.rotate_left(blind);
                let before = edges.clone();
                prefer_open_entry(&floor, &floor, &mut edges, options).unwrap();
                assert_eq!(edges, before, "closed pocket keeps its seam");
                prefer_open_entry(&floor, &grown, &mut edges, options).unwrap();
                assert!(edges[0].tangent_at(0.).unwrap().get().dot(inward) > 0.99);
                let approach = edges.remove(0);
                assert_eq!(approach.to(), edges[0].from());
                assert!((approach.length() - beyond.length()).abs() < 1e-6);
                let seam = before.iter().position(|s| *s == edges[0]).unwrap();
                let mut expected = before;
                expected.rotate_left(seam);
                assert_eq!(edges, expected);
                edges = edges.iter().rev().map(|s| s.reversed()).collect();
            }
        }
    }

    #[test]
    fn each_floor_keeps_its_rows_when_a_distant_floor_is_added_or_removed() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 8.0).unwrap();
        let ctx = PatternCtx {
            op: &OpId("independent-floor-rows".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: -3.0,
            cancellation: &Default::default(),
        };
        let opts = OffsetOptions::default();
        // Two perpendicular lands at the same height. Their centres have
        // different phases at this pitch, and their long axes disagree.
        let tall = Region2::rectangle(Point2::new(10., -17.), Point2::new(16.5, 34.)).unwrap();
        let long = Region2::rectangle(Point2::new(-41., 7.), Point2::new(-6., 12.)).unwrap();
        let both = combine(&ctx, &tall, &long, BooleanOp::Union, opts).unwrap();
        for zigzag in [true, false] {
            for angle_rad in [None, Some(0.37)] {
                let finish = FloorFinish::new(FloorOptions {
                    stepover_mm: 2.0,
                    wall_allowance_mm: 0.0,
                    floor_allowance_mm: 0.0,
                    pattern: FloorPattern::Parallel { angle_rad, zigzag },
                    boundary_cleanup: false,
                    direction: FloorDirection::Climb,
                    detect_z: None,
                    opening_mode: FloorOpeningMode::Keep,
                });
                let paths = |region: &Region2, right: bool| {
                    let mut passes = Vec::new();
                    let ctx = PatternCtx {
                        region: Some(region),
                        ..ctx
                    };
                    finish.fill(&ctx, region, None, opts, &mut passes).unwrap();
                    passes
                        .into_iter()
                        .filter_map(|pass| {
                            let Pass::Chart { path, .. } = pass else {
                                panic!("expected a floor pass")
                            };
                            ((path.segments[0].from().x > 0.) == right).then_some(path.segments)
                        })
                        .collect::<Vec<_>>()
                };
                for (region, right) in [(&tall, true), (&long, false)] {
                    let own = paths(region, right);
                    assert!(own.len() > 1);
                    let combined = paths(&both, right);
                    assert_eq!(
                        combined.len(),
                        own.len(),
                        "zigzag={zigzag} angle={angle_rad:?}"
                    );
                    for (a, b) in combined.iter().zip(&own) {
                        assert_eq!(a.len(), b.len());
                        for (x, y) in a.iter().zip(b) {
                            assert!(
                                x.from().distance(y.from()) < 1e-7
                                    && x.to().distance(y.to()) < 1e-7
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floor_fill_preserves_cut_direction_and_finishes_with_wall_loop() {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let region = Region2::rectangle(Point2::ZERO, Point2::new(10.0, 12.0)).unwrap();
        let cutter = Cutter::new(CutterShape::Flat { diameter: 4.0 }, 8.0).unwrap();
        let ctx = PatternCtx {
            op: &OpId("test-floor-fill".into()),
            chart: &chart,
            region: Some(&region),
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: -3.0,
            cancellation: &Default::default(),
        };
        let fill = |pattern, direction| {
            let mut passes = Vec::new();
            FloorFinish::new(FloorOptions {
                stepover_mm: 2.0,
                wall_allowance_mm: 0.0,
                floor_allowance_mm: 0.0,
                pattern,
                boundary_cleanup: false,
                direction,
                detect_z: None,
                opening_mode: FloorOpeningMode::Keep,
            })
            .fill(&ctx, &region, None, OffsetOptions::default(), &mut passes)
            .unwrap();
            passes
                .into_iter()
                .map(|pass| {
                    let Pass::Chart { path, .. } = pass else {
                        panic!("expected chart pass")
                    };
                    path.segments
                })
                .collect::<Vec<_>>()
        };
        for inside_out in [false, true] {
            let passes = fill(FloorPattern::Offset { inside_out }, FloorDirection::Climb);
            let areas: Vec<f64> = passes
                .iter()
                .map(|segments| {
                    segments
                        .iter()
                        .map(|segment| segment.from().perp_dot(segment.to()) / 2.0)
                        .sum()
                })
                .collect();
            assert_eq!(areas.len(), 3);
            let [first, second, wall] = areas.try_into().unwrap();
            assert!((wall - region.area()).abs() < 1.0e-8);
            if inside_out {
                assert!(0.0 < first && first < second);
            } else {
                assert!(first < second && second < 0.0);
            }
        }
        for (direction, climb) in [
            (FloorDirection::Climb, true),
            (FloorDirection::Conventional, false),
        ] {
            for zigzag in [false, true] {
                let mut passes = fill(
                    FloorPattern::Parallel {
                        angle_rad: Some(0.0),
                        zigzag,
                    },
                    direction,
                );
                if zigzag {
                    let wall = passes.pop().unwrap();
                    assert!(wall.len() > 1, "final closed wall loop");
                    let signed_area: f64 = wall
                        .iter()
                        .map(|segment| segment.from().perp_dot(segment.to()) / 2.0)
                        .sum();
                    assert!((signed_area.abs() - region.area()).abs() < 1.0e-8);
                    assert_eq!(signed_area.is_sign_positive(), climb);
                }
                for (row, pass) in passes.iter().enumerate() {
                    assert!(matches!(pass.as_slice(), [Seg2::Line { .. }]));
                    let forward = (row % 2 == 0 || !zigzag) != climb;
                    assert_eq!(pass[0].to().x > pass[0].from().x, forward);
                }
            }
        }
    }
}

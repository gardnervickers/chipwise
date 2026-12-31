//! Stock-aware exterior contours on planar charts.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use chipwise_camcore::{
    pattern::{ChartPath, ContourPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_geom::{
    Point2, Rigid, StandardChart, Unit3,
    plane2d::{
        BooleanOp, Contour2, EdgeKind, OffsetOptions, Plane2dError, Region2, Seg2,
        classify_open_contour, stock_band_width,
    },
    tolerance::ToleranceStage,
};
use chipwise_stockview::{Grid2, PlaneFrame, PlaneSection, Region};
use chipwise_toolpath::{Feed, MoveKind};

use super::{
    Boundary, Compensation, Contour, MAX_PASSES, MetricFrame, PreparedContour, Side, TabPlacement,
    Tabs, positive, project_fixed_tab_sites,
};

/// Stock beyond the wall, in cutter diameters, past which an outside profile
/// cuts one slot round the part instead of clearing the blank to its edge.
const CUT_OUT_WIDTHS: f64 = 2.0;

/// Cutting limits and feeds for an exterior profile that may encounter uncut stock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StockCutting {
    /// Maximum radial finish engagement, in mm.
    pub finish_stepover: f64,
    /// Maximum radial side-roughing engagement, in mm.
    pub rough_stepover: f64,
    /// Maximum side-roughing stepdown, in mm.
    pub rough_stepdown: f64,
    /// Side-roughing feed, in mm/min.
    pub rough_feed: f64,
    /// Maximum opening-slot stepdown, in mm.
    pub slot_stepdown: f64,
    /// Opening-slot feed, in mm/min.
    pub slot_feed: f64,
}

/// Cutting settings actually used by the stock-aware pattern.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct StockReport {
    /// Maximum number of roughing rings at any one boundary.
    pub rough_rings: usize,
    /// Largest axial increment used by a roughing ring.
    pub rough_stepdown: f64,
    /// Largest axial increment used to open a closed first ring.
    pub slot_stepdown: f64,
    /// Largest axial increment of the finishing passes.
    pub finish_stepdown: f64,
}

/// Apply the planar incoming-stock planner, retaining the normal contour when no roughing is needed.
pub struct StockContour<'a> {
    profile: &'a Contour,
    cutting: Option<StockCutting>,
    feeds: Option<(f64, f64)>,
    ramped_entries: bool,
    lateral_leads: bool,
    /// Angle of entry ramps along the ring, in radians.
    ramp_angle: f64,
    /// Start every ramp above the top the profile was given, and none just
    /// above the stock.
    open_entries: bool,
    nominal_tabs: Option<Tabs>,
    /// Whether a generation started a ramp just above the stock. Shared
    /// with the ramped form of this pattern.
    low_entry: Arc<AtomicBool>,
    report: OnceLock<StockReport>,
}

impl StockContour<'_> {
    /// Whether a generation of this pattern, or of its ramped form, started
    /// a ramp just above the stock, below the top the profile was given. If
    /// such a plan then finds no way in, [Self::with_open_entries] plans it
    /// the other way.
    pub fn started_low(&self) -> bool {
        self.low_entry.load(Ordering::Relaxed)
    }

    /// Start every ramp above the top the profile was given, in the open
    /// air over the whole blank, where an entry needs no proof against the
    /// stock.
    pub fn with_open_entries(&self) -> Self {
        Self {
            profile: self.profile,
            cutting: self.cutting,
            feeds: self.feeds,
            ramped_entries: self.ramped_entries,
            lateral_leads: self.lateral_leads,
            ramp_angle: self.ramp_angle,
            open_entries: true,
            nominal_tabs: self.nominal_tabs.clone(),
            low_entry: Arc::default(),
            report: OnceLock::new(),
        }
    }

    /// Whether some finishing pass below the first level takes the
    /// linker's lateral leads. Such a lead starts in the space the levels
    /// above it cut, which the stock from before the operation does not
    /// show.
    pub fn leads_below_first_level(&self) -> bool {
        self.lateral_leads
            && !self.ramped_entries
            && self.profile.top - self.profile.floor > self.profile.stepdown
    }

    /// Read the settings used by the first generation of this pattern.
    pub fn report(&self) -> StockReport {
        self.report.get().copied().unwrap_or_default()
    }

    /// Set the finishing and ramp feeds when an operation needs roughing.
    pub fn with_feeds(mut self, finish: f64, ramp: f64) -> Self {
        self.feeds = Some((finish, ramp));
        self
    }

    /// Use the nominal closed guide in part coordinates for automatic tabs.
    /// Supply the same settings to each opposing setup.
    pub fn with_part_frame_tabs(mut self, nominal: Option<&Tabs>) -> Self {
        self.nominal_tabs = nominal.cloned();
        self
    }

    /// Ramp on the same cutter track when clipped entries cannot be linked.
    pub fn with_ramped_entries(&self) -> Self {
        Self {
            profile: self.profile,
            cutting: self.cutting,
            feeds: self.feeds,
            ramped_entries: true,
            lateral_leads: self.lateral_leads,
            ramp_angle: self.ramp_angle,
            open_entries: self.open_entries,
            nominal_tabs: self.nominal_tabs.clone(),
            low_entry: Arc::clone(&self.low_entry),
            report: OnceLock::new(),
        }
    }

    /// Ramp onto closed rings at `angle` radians, between 0 and 90 degrees
    /// exclusive. The default is 8 degrees.
    pub fn with_ramp_angle(mut self, angle: f64) -> Self {
        self.ramp_angle = angle;
        self
    }

    /// Leave finishing entries to the linker's lateral leads, so a finish
    /// pass enters and leaves off the wall instead of ramping on it. The
    /// ramped retry keeps entries on the cutter track.
    pub fn with_lateral_leads(mut self, lateral_leads: bool) -> Self {
        self.lateral_leads = lateral_leads;
        self
    }
}

impl Pattern for StockContour<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let (mut prepared, report) = self.profile.prepare_with_stock(
            ctx,
            self.cutting,
            self.ramped_entries,
            self.lateral_leads && !self.ramped_entries,
            self.ramp_angle,
            (!self.open_entries).then_some(&*self.low_entry),
            self.nominal_tabs.as_ref(),
        )?;
        if let Some((finish, ramp)) = self.feeds.filter(|_| report.rough_rings > 0) {
            for pass in &mut prepared.passes {
                if let Pass::Chart { path, .. } = pass {
                    let intents = path
                        .intent
                        .get_or_insert_with(|| vec![SegmentIntent::default(); path.segments.len()]);
                    for intent in intents {
                        intent.feed = Some(intent.feed.unwrap_or(Feed::PerMinute(
                            if intent.kind == Some(MoveKind::Ramp) {
                                ramp
                            } else {
                                finish
                            },
                        )));
                    }
                }
            }
        }
        let _ = self.report.set(report);
        Ok(prepared.passes)
    }
}

/// The grid on which the stock's section above a level is read.
fn section_pitch(ctx: &PatternCtx<'_>) -> f64 {
    ctx.tolerance.total().max(0.2)
}

/// The chart's plane at a depth, with the chart's own X and Y.
fn floor_plane(ctx: &PatternCtx<'_>, frame: &PlaneFrame, depth: f64) -> Result<PlaneFrame, String> {
    let matrix = frame.to_matrix();
    let x = Unit3::new(matrix.x_axis.truncate()).ok_or("The chart has no X direction.")?;
    let y = Unit3::new(matrix.y_axis.truncate()).ok_or("The chart has no Y direction.")?;
    let origin = ctx
        .chart
        .lift(Point2::ZERO, depth)
        .map_err(|error| error.to_string())?
        .point;
    Rigid::from_axes(origin, x, y, 1e-10).map_err(|error| error.to_string())
}

impl Contour {
    /// Wrap a profile with a planner that roughs material from incoming stock.
    /// Requires a planar chart. Use a fixed chart-normal tool axis for stock-aware cuts.
    /// For an ordinary contour without stock roughing, use the contour directly.
    pub fn from_stock(&self, cutting: StockCutting) -> StockContour<'_> {
        StockContour {
            cutting: Some(cutting),
            ..self.with_stock_entries()
        }
    }

    /// Keep the exterior stock entry policy on the commanded contour track.
    pub fn with_stock_entries(&self) -> StockContour<'_> {
        StockContour {
            profile: self,
            cutting: None,
            feeds: None,
            ramped_entries: false,
            lateral_leads: false,
            ramp_angle: DEFAULT_RAMP_ANGLE_DEG.to_radians(),
            open_entries: false,
            nominal_tabs: None,
            low_entry: Arc::default(),
            report: OnceLock::new(),
        }
    }

    fn prepare_with_stock(
        &self,
        ctx: &PatternCtx<'_>,
        cutting: Option<StockCutting>,
        ramped_entries: bool,
        lateral_leads: bool,
        ramp_angle: f64,
        low_entry: Option<&AtomicBool>,
        nominal: Option<&Tabs>,
    ) -> Result<(PreparedContour, StockReport), PlanError> {
        if !(ramp_angle > 0.0 && ramp_angle < std::f64::consts::FRAC_PI_2) {
            return Err(self.error(
                ctx,
                PlanErrorKind::InvalidInput,
                "The ramp angle must be above 0 and below 90 degrees.",
            ));
        }
        // Stock levels and engagement widths both use sections parallel to the
        // chart plane. A radial section cannot be substituted by skipping rings.
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(self.error(
                ctx,
                PlanErrorKind::UnsupportedChart,
                "Stock-aware contour roughing requires a planar chart.",
            ));
        };
        // Wear compensation changes on a lead the linker places from the
        // pass's own top, so those profiles keep the top they were given.
        let levels_top = if self.compensation == Compensation::Wear {
            self.top
        } else {
            let sampled_top = self.stock_top(ctx, &frame);
            let top = if cutting.is_some() {
                sampled_top?
            } else {
                // The nominal contour still links and verifies against stock.
                // The sample here only refines its reported engagement.
                sampled_top.unwrap_or(None)
            };
            top.unwrap_or(self.top)
        };
        let starts = RampStarts {
            open: self.top + ctx.tolerance.total().max(0.5),
            stock_top: (levels_top < self.top).then_some(levels_top),
            low_entry,
            slope: chipwise_trig::tan(ramp_angle),
        };
        self.prepare_from_top(
            ctx,
            &frame,
            cutting,
            ramped_entries,
            lateral_leads,
            levels_top,
            starts,
            nominal,
        )
    }

    /// The top of the stock that is there, when it is below the top this
    /// profile was given: the top of the blank's box, which earlier cuts may
    /// have taken down, and which a blank that is not a box square to the
    /// chart never reaches over most of its plan. Levels above the stock
    /// would be cut in air.
    ///
    /// The cutting levels start there. Where a ramp starts is a separate
    /// choice ([RampStarts]): a start just above the stock is inside the
    /// blank's box, where the linker has to prove its way in.
    ///
    /// The stock's top is the highest of its heights over a grid on the
    /// plan of everything standing above the floor. A grid can miss a peak
    /// narrower than its pitch, a quarter of the cutter's diameter at most;
    /// the first level then takes that much more than a step there.
    fn stock_top(
        &self,
        ctx: &PatternCtx<'_>,
        frame: &PlaneFrame,
    ) -> Result<Option<f64>, PlanError> {
        let Some(stock) = ctx.stock else {
            return Ok(None);
        };
        let failed = |message: String| self.error(ctx, PlanErrorKind::InvalidInput, &message);
        let plane = floor_plane(ctx, frame, self.floor).map_err(failed)?;
        let incoming = stock
            .section_above(&plane, None, section_pitch(ctx))
            .map_err(|error| failed(error.to_string()))?;
        if incoming.region.components().is_empty() {
            return Ok(None);
        }
        let radius = ctx.cutter.profile().max_radius();
        let pitch = (radius / 2.0).clamp(0.2, 1.0);
        let grid = Grid2::from_pitch(incoming.region.bounds(), pitch)
            .map_err(|error| failed(error.to_string()))?;
        // Only the top is asked for. A cut that leaves the top where it was
        // leaves this answer, and a plan made from it, as they were.
        let Some(highest) = stock
            .top_height(&plane, grid)
            .map_err(|error| failed(error.to_string()))?
        else {
            return Ok(None);
        };
        let top = self.floor + highest;
        // A top within a micron of the given one is the given one.
        Ok((top > self.floor + 1e-6 && top < self.top - 1e-3).then_some(top))
    }

    /// `levels_top` is where the cutting levels start: [Self::top], or the
    /// stock's own top below it.
    fn prepare_from_top(
        &self,
        ctx: &PatternCtx<'_>,
        frame: &PlaneFrame,
        cutting: Option<StockCutting>,
        ramped_entries: bool,
        lateral_leads: bool,
        levels_top: f64,
        starts: RampStarts<'_>,
        nominal: Option<&Tabs>,
    ) -> Result<(PreparedContour, StockReport), PlanError> {
        let finishing_only = || {
            self.prepare_with_tab_sites(ctx, nominal).map(|prepared| {
                let cut_height = self.top - self.floor;
                let level_increment = cut_height / (cut_height / self.stepdown).ceil();
                (
                    prepared,
                    StockReport {
                        finish_stepdown: level_increment.min(levels_top - self.floor),
                        ..StockReport::default()
                    },
                )
            })
        };
        let (Some(stock), Some(cutting)) = (ctx.stock, cutting) else {
            return finishing_only();
        };
        if self
            .boundaries
            .iter()
            .any(|boundary| boundary.side != Side::Outside || !boundary.contour.is_closed())
        {
            return finishing_only();
        }

        self.levels(ctx, super::ProfileMode::Cut, MAX_PASSES)?;
        let radius = ctx.cutter.profile().max_radius();
        if ![
            radius,
            cutting.finish_stepover,
            cutting.rough_stepover,
            cutting.rough_stepdown,
            cutting.rough_feed,
            cutting.slot_stepdown,
            cutting.slot_feed,
        ]
        .into_iter()
        .all(positive)
        {
            return Err(self.error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Stock-aware contour cutting requires positive cutting limits and feeds.",
            ));
        }
        let fitting_share = ctx.tolerance.share(ToleranceStage::Fitting);
        let tol = (fitting_share / 8.0).clamp(1e-7, 0.01);
        let options = OffsetOptions { tolerance_mm: tol };
        let section_pitch = section_pitch(ctx);
        let section = |depth| -> Result<_, PlanError> {
            let map_error =
                |message: String| self.error(ctx, PlanErrorKind::InvalidInput, &message);
            let plane = floor_plane(ctx, frame, depth).map_err(map_error)?;
            stock
                .section_above(&plane, None, section_pitch)
                .map_err(|error| map_error(error.to_string()))
        };
        let incoming = section(self.floor)?;
        if incoming.region.components().is_empty() {
            return finishing_only();
        }

        let finishing_allowance = self.finishing.map_or(cutting.finish_stepover, |finish| {
            finish.stepover * finish.count as f64
        });
        // A reserve below the modeled width leaves room for the curved cutting
        // edge and approximate offsets, especially where an offset rounds a corner.
        let spacing = cutting.rough_stepover.min(radius) * 0.9;
        let air_margin = ctx.tolerance.total().max(0.1);
        // A sampled boundary can sit inside the remaining stock. Give the
        // prepared entry room for a cell of section error before link checks.
        let entry_clearance = radius + air_margin + section_pitch;
        let convex_enclosure = convex_enclosure(&incoming.region, tol);
        // A separating half-plane of a convex enclosure also bounds the
        // material inside it. Use the enclosure for the cutter cap proof,
        // and the actual stock section for roughing width and access.
        let cap = radius
            * (1.0 - (0.5 * (1.0 - cutting.rough_stepover.min(radius) / radius).acos()).cos());
        let tab_layouts = self.tabs_by_boundary(ctx, tol)?;
        let mut layouts = Vec::with_capacity(self.boundaries.len());
        for (boundary, layout) in self.boundaries.iter().zip(tab_layouts) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let geometry_error = |error| boundary.geometry_error(ctx, self.floor, error);
            let target = Region2::from_contours(vec![boundary.contour.clone()], tol)
                .map_err(geometry_error)?;
            let wall = if self.radial_stock > 0.0 {
                target
                    .offset(self.radial_stock, options)
                    .map_err(geometry_error)?
                    .region
            } else {
                target
            };
            let width =
                stock_width(&incoming, &wall, air_margin / 4.0, options).map_err(geometry_error)?;
            let mut rings = Vec::new();
            let mut slotted = false;
            let finish_reaches_stock = || {
                let offset = boundary.offset(
                    MetricFrame::IDENTITY,
                    radius + self.radial_stock,
                    options,
                    tol,
                    fitting_share,
                )?;
                for ring in offset.rings {
                    if classify_open_contour(&ring, &incoming.region, -radius)?
                        .iter()
                        .any(|edge| edge.kind == EdgeKind::Closed)
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            if width > cutting.finish_stepover + ctx.tolerance.total()
                && finish_reaches_stock().map_err(geometry_error)?
            {
                // Reserve stock for the finish passes. If the authored reserve
                // exceeds the incoming band, the original finishing paths suffice.
                let excess = (width - finishing_allowance).max(0.0);
                // Holding tabs need stock to hold on to, and a blank that
                // runs well past the part is a plate the part is cut out
                // of: one slot round the part, with the rest left standing.
                let cut_out = layout.is_some() || excess > CUT_OUT_WIDTHS * 2.0 * radius;
                slotted = cut_out && excess > spacing;
                let outer_span = if cut_out {
                    0.0
                } else if convex_enclosure.is_some() {
                    (excess - cap * 0.75).max(0.0)
                } else {
                    (excess - spacing).max(0.0)
                };
                let count = if excess > 0.0 {
                    ((outer_span / spacing).ceil() as usize).saturating_add(1)
                } else {
                    0
                };
                if count > MAX_PASSES {
                    return Err(boundary.error(
                        ctx,
                        self.floor,
                        PlanErrorKind::InvalidInput,
                        "Contour roughing exceeds the pass limit. Increase roughing stepover."
                            .into(),
                    ));
                }
                for index in (0..count).rev() {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    let extra = if count > 1 {
                        outer_span * (index as f64 / (count - 1) as f64)
                    } else {
                        0.0
                    };
                    let distance = radius + self.radial_stock + finishing_allowance + extra;
                    let offset = boundary
                        .offset(MetricFrame::IDENTITY, distance, options, tol, fitting_share)
                        .map_err(geometry_error)?;
                    for ring in offset.rings {
                        let ring = if boundary.reverse(&ring, self.direction.climb_at(0), true) {
                            ring.reversed()
                        } else {
                            ring
                        };
                        let access = clip_ring(&ring, &incoming.region, entry_clearance, tol, true)
                            .map_err(geometry_error)?;
                        if !access.is_empty() {
                            rings.push(Ring {
                                distance,
                                source: offset.source.clone(),
                                path: ring,
                                access,
                            });
                        }
                    }
                }
            }
            layouts.push((rings, slotted, layout));
        }
        if layouts.iter().all(|(rings, _, _)| rings.is_empty()) {
            return finishing_only();
        }
        let height = levels_top - self.floor;
        let depth_count = (height / cutting.rough_stepdown).ceil() as usize;
        let rough_step = height / depth_count as f64;
        if depth_count > MAX_PASSES {
            return Err(self.error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Contour roughing exceeds the pass limit. Increase roughing stepdown.",
            ));
        }

        let mut report = StockReport::default();
        let mut planned = Vec::new();
        for (boundary, (rings, slotted, layout)) in self.boundaries.iter().zip(layouts) {
            let geometry_error = |error| boundary.geometry_error(ctx, self.floor, error);
            let fixed_nominal = nominal.filter(|tabs| {
                matches!(
                    tabs.placement,
                    TabPlacement::Count(_) | TabPlacement::Spacing(_)
                )
            });
            let tabs = if rings.is_empty() {
                layout.clone()
            } else if let (Some(nominal), Some(tabs)) = (fixed_nominal, &layout) {
                if rings.len() != 1 {
                    return Err(boundary.tab_error(
                        ctx,
                        self.floor,
                        MetricFrame::IDENTITY,
                        Plane2dError::Topology(
                            "Part-frame holding tabs require one closed cutter path per boundary",
                        ),
                    ));
                }
                let sites = boundary.part_frame_tab_sites(ctx, self.floor, nominal, radius, tol)?;
                Some(Tabs {
                    placement: TabPlacement::Positions(sites),
                    ..tabs.clone()
                })
            } else {
                layout
                    .as_ref()
                    .map(|tabs| anchored_tabs(self, boundary, tabs, radius, options, fitting_share))
                    .transpose()
                    .map_err(|error| {
                        boundary.tab_error(ctx, self.floor, MetricFrame::IDENTITY, error)
                    })?
            };
            let has_slot = match (rings.first(), &convex_enclosure) {
                (Some(ring), Some(enclosure)) => {
                    classify_open_contour(&ring.path, enclosure, cap - radius)
                        .map_err(geometry_error)?
                        .iter()
                        .any(|edge| edge.kind == EdgeKind::Closed)
                }
                (Some(_), None) => true,
                (None, _) => false,
            };
            let slot_count = (rough_step / cutting.slot_stepdown).ceil() as usize;
            if has_slot && slot_count.saturating_mul(depth_count) > MAX_PASSES {
                return Err(self.error(
                    ctx,
                    PlanErrorKind::InvalidInput,
                    "Contour opening exceeds the pass limit. Increase slotting stepdown.",
                ));
            }
            report.rough_rings = report.rough_rings.max(rings.len());
            if !rings.is_empty() {
                // The depth each ring was last cut to all the way round.
                let mut cut_round: Vec<Option<f64>> = vec![None; rings.len()];
                // The depth above which each ring had no stock within its
                // reach: a level it was left out of, since a level's
                // section is all the stock standing above it.
                let mut clear_above: Vec<Option<f64>> = vec![None; rings.len()];
                for level in 1..=depth_count {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    let depth = if level == depth_count {
                        self.floor
                    } else {
                        levels_top - rough_step * level as f64
                    };
                    let previous = levels_top - rough_step * (level - 1) as f64;
                    let layer = if level == depth_count {
                        incoming.clone()
                    } else {
                        section(depth)?
                    };
                    for (index, ring) in rings.iter().enumerate() {
                        let slot = has_slot && index == 0;
                        let count = if slot { slot_count } else { 1 };
                        let ap = (previous - depth) / count as f64;
                        let feed = if slot {
                            cutting.slot_feed
                        } else {
                            cutting.rough_feed
                        };
                        for increment in 1..=count {
                            let tip = if increment == count {
                                depth
                            } else {
                                previous - ap * increment as f64
                            };
                            let access = if tabs
                                .as_ref()
                                .is_some_and(|tabs| tip < self.floor + tabs.height)
                            {
                                vec![ring.path.clone()]
                            } else if layer.region == incoming.region {
                                ring.access.clone()
                            } else {
                                clip_ring(&ring.path, &layer.region, entry_clearance, tol, true)
                                    .map_err(geometry_error)?
                            };
                            if access.is_empty() {
                                clear_above[index] = Some(tip);
                                continue;
                            }
                            // A ramp retry needs one uninterrupted cutter track.
                            let access = if ramped_entries {
                                vec![ring.path.clone()]
                            } else {
                                access
                            };
                            for access in access {
                                // A pass that rides over tabs leaves no
                                // level floor to start the next one from.
                                let level_round = access.is_closed()
                                    && !tabs
                                        .as_ref()
                                        .is_some_and(|tabs| tip < self.floor + tabs.height);
                                let above = cut_round[index];
                                cut_round[index] = level_round.then_some(tip);
                                let pass = rough_pass(
                                    self,
                                    boundary,
                                    ctx,
                                    ring,
                                    access,
                                    tip,
                                    feed,
                                    tol,
                                    radius,
                                    tabs.as_ref(),
                                    fixed_nominal.map(|_| fitting_share),
                                    starts,
                                    above,
                                    clear_above[index],
                                )?;
                                if planned.len() == MAX_PASSES {
                                    return Err(self.error(
                                        ctx,
                                        PlanErrorKind::InvalidInput,
                                        "Contour exceeds the maximum number of passes.",
                                    ));
                                }
                                planned.push(pass);
                                if slot {
                                    report.slot_stepdown = report.slot_stepdown.max(ap);
                                } else {
                                    report.rough_stepdown = report.rough_stepdown.max(ap);
                                }
                            }
                        }
                    }
                }
            }

            let mut finish = self.clone();
            finish.boundaries = vec![boundary.clone()];
            finish.tabs = layout;
            let max_finish_depth = height / (height / finish.stepdown).ceil();
            report.finish_stepdown = report.finish_stepdown.max(max_finish_depth);
            if rings.is_empty() {
                planned.extend(finish.prepare_with_tab_sites(ctx, fixed_nominal)?.passes);
                continue;
            }
            // Finishing passes beside roughing rings are entered by a ramp
            // from above the given top or by a lead at depth, both placed
            // below. Their levels start where the stock does.
            finish.top = levels_top;

            let count = self.finishing.map_or(1, |finish| finish.count);
            let step = self.finishing.map_or(0.0, |finish| finish.stepover);
            finish.finishing = None;
            if self.finishing.is_some() {
                finish.tabs = tabs.filter(|tabs| tabs.on_finishing);
            }
            for index in (0..count).rev() {
                finish.radial_stock = self.radial_stock + index as f64 * step;
                finish.spring_pass = self.spring_pass && index == 0;
                let mut prepared = finish.prepare_with_tab_sites(ctx, fixed_nominal)?;
                for pass in &mut prepared.passes {
                    if let Pass::Chart {
                        info,
                        path,
                        projection,
                    } = pass
                    {
                        *projection = Some(Projection::CheckOnlyAnalytic);
                        // A pass that rides over holding tabs still starts and
                        // ends at full depth, clear of the tabs.
                        let ends_at_depth = path.depths.as_ref().is_none_or(|depths| {
                            [depths.first(), depths.last()]
                                .into_iter()
                                .flatten()
                                .all(|depth| (depth - info.depth).abs() <= tol)
                        });
                        if lateral_leads && info.wear.is_none() && ends_at_depth && !slotted {
                            // The roughing rings have cleared the band outside
                            // the finishing skin, so the linker can place the
                            // requested leads and enter beyond the wall. A
                            // slot a cutter wide has no room for them, and
                            // the pass ramps down inside it instead.
                            continue;
                        }
                        info.prepared_entry = true;
                        let ring = Contour2::new(path.segments.clone(), true, tol)
                            .map_err(geometry_error)?;
                        if (ramped_entries || path.depths.is_some()) && info.wear.is_none() {
                            let top = starts.height(ctx, path, info.depth, tol, None, None);
                            add_ramp(path, info.depth, top, starts.slope, tol)
                                .map_err(geometry_error)?;
                        } else if path.depths.is_none()
                            && let Some(access) =
                                clip_ring(&ring, &incoming.region, entry_clearance, tol, false)
                                    .map_err(geometry_error)?
                                    .pop()
                        {
                            if access.is_closed() && info.wear.is_none() {
                                let top = starts.height(ctx, path, info.depth, tol, None, None);
                                add_ramp(path, info.depth, top, starts.slope, tol)
                                    .map_err(geometry_error)?;
                            } else {
                                path.segments = access.segments().to_vec();
                            }
                        }
                    }
                }
                planned.append(&mut prepared.passes);
            }
        }
        if planned.len() > MAX_PASSES {
            return Err(self.error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Contour exceeds the maximum number of passes.",
            ));
        }
        for (index, pass) in planned.iter_mut().enumerate() {
            if let Pass::Chart { info, .. } = pass {
                info.id = index as u32;
            }
        }
        Ok((
            PreparedContour {
                passes: planned,
                notes: Vec::new(),
            },
            report,
        ))
    }
}

struct Ring {
    distance: f64,
    source: Contour2,
    path: Contour2,
    access: Vec<Contour2>,
}

fn anchored_tabs(
    profile: &Contour,
    boundary: &Boundary,
    tabs: &Tabs,
    radius: f64,
    options: OffsetOptions,
    fitting_share: f64,
) -> Result<Tabs, Plane2dError> {
    if matches!(tabs.placement, TabPlacement::Positions(_)) {
        return Ok(tabs.clone());
    }
    let tol = options.tolerance_mm;
    let offset = boundary.offset(
        MetricFrame::IDENTITY,
        radius + profile.radial_stock,
        options,
        tol,
        fitting_share,
    )?;
    let mut anchors = Vec::new();
    for ring in offset.rings {
        let ring = if boundary.reverse(&ring, profile.direction.climb_at(0), true) {
            ring.reversed()
        } else {
            ring
        };
        let plan = tabs.plan(&ring, radius, tol, tabs.placement.clone())?;
        anchors.extend(plan.intervals().iter().map(|interval| {
            let point = plan
                .contour()
                .point_at(interval.start_mm.midpoint(interval.end_mm));
            offset.source.closest_point(point)
        }));
    }
    Ok(Tabs {
        placement: TabPlacement::Positions(anchors),
        ..tabs.clone()
    })
}

fn stock_width(
    stock: &PlaneSection,
    wall: &Region2,
    tolerance: f64,
    options: OffsetOptions,
) -> Result<f64, Plane2dError> {
    let width = stock
        .region
        .components()
        .iter()
        .try_fold(0.0_f64, |width, component| {
            component
                .outer
                .segments()
                .iter()
                .try_fold(width, |width, &edge| {
                    Ok::<_, Plane2dError>(
                        stock_band_width(edge, wall, tolerance)?
                            .map_or(width, |band| width.max(band.upper_mm)),
                    )
                })
        })?;
    if convex(wall) {
        return Ok(width);
    }

    // A recess can contain the farthest stock in its interior, where a
    // stock-edge measurement alone misses it.
    let covers = |distance: f64| -> Result<bool, Plane2dError> {
        let envelope = wall.offset(distance, options)?.region;
        Ok(stock
            .region
            .boolean(&envelope, BooleanOp::Difference, options)?
            .region
            .components()
            .is_empty())
    };
    let mut low = width;
    let guard = options.tolerance_mm;
    if covers(low + guard)? {
        return Ok(low + guard);
    }
    let seed = wall.components()[0].outer.segments()[0].from();
    let bounds = stock.region.bounds();
    let mut high = (bounds.min - seed)
        .abs()
        .max((bounds.max - seed).abs())
        .length()
        + tolerance;
    while high - low > tolerance {
        let mid = low.midpoint(high);
        if mid == low || mid == high {
            break;
        }
        if covers(mid)? {
            high = mid;
        } else {
            low = mid;
        }
    }
    Ok(high + guard)
}

fn convex(stock: &Region2) -> bool {
    matches!(stock.components(), [component] if component.holes.is_empty()
        && convex_outer(&component.outer))
}

fn convex_enclosure(stock: &Region2, tol: f64) -> Option<Region2> {
    let [component] = stock.components() else {
        return None;
    };
    if !convex_outer(&component.outer) {
        return None;
    }
    if component.holes.is_empty() {
        return Some(stock.clone());
    }
    Region2::from_contours(vec![component.outer.clone()], tol).ok()
}

fn convex_outer(outer: &Contour2) -> bool {
    let edges = outer.segments();
    edges
        .iter()
        .zip(edges.iter().cycle().skip(1))
        .all(|(a, b)| {
            !matches!(a, Seg2::Arc { ccw: false, .. })
                && a.tangent_at(1.0)
                    .ok()
                    .zip(b.tangent_at(0.0).ok())
                    .is_some_and(|(a, b)| a.get().perp_dot(b.get()) >= -64.0 * f64::EPSILON)
        })
}

/// Open the ring in an air span. Keep a short stretch of air at both endpoints
/// so a tangent approach remains available even after geometry rounding.
fn clip_ring(
    ring: &Contour2,
    stock: &Region2,
    clearance: f64,
    tol: f64,
    roughing: bool,
) -> Result<Vec<Contour2>, Plane2dError> {
    let mut air = Vec::<(f64, f64)>::new();
    let mut distance = 0.0;
    let mut segment = 0;
    for edge in classify_open_contour(ring, stock, -clearance)? {
        while segment < edge.segment_index {
            distance += ring.segments()[segment].length();
            segment += 1;
        }
        if edge.kind == EdgeKind::Open {
            let len = edge.segment.length();
            let start = distance + len * edge.fraction.start;
            let end = distance + len * edge.fraction.end;
            if let Some(last) = air.last_mut().filter(|last| (last.1 - start).abs() <= tol) {
                last.1 = end;
            } else {
                air.push((start, end));
            }
        }
    }
    let length = ring.length();
    if air.len() == 1 && air[0].0 == 0.0 && length - air[0].1 <= tol {
        return Ok(Vec::new());
    }
    if air.first().is_some_and(|gap| gap.0 == 0.0)
        && air.last().is_some_and(|gap| length - gap.1 <= tol)
    {
        let (_, end) = air.remove(0);
        air.last_mut().unwrap().1 = length + end;
    }
    // On a rectangular blank the outer offsets often touch only the
    // corners. Open every long air span so the linker can cross it at
    // clearance. Keep short gaps in the cut to avoid a succession of
    // small retracts. A finishing pass retains one continuous track.
    let longest = air
        .iter()
        .copied()
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
    air.retain(|&gap| {
        let span = gap.1 - gap.0;
        span >= 8.0 * tol && (Some(gap) == longest || (roughing && span > 4.0 * clearance))
    });
    if air.is_empty() {
        return Ok(vec![ring.clone()]);
    }
    let lead = |(start, end): (f64, f64)| ((end - start) / 4.0).min(1.0);
    let mut paths = Vec::with_capacity(air.len());
    for (&gap, &next) in air.iter().zip(air.iter().cycle().skip(1)) {
        let from = (gap.1 - lead(gap)).rem_euclid(length);
        let to = (next.0 + lead(next)).rem_euclid(length);
        let mut segments = window(
            ring.segments(),
            from,
            if to > from { to } else { length },
            tol,
        )?;
        if to < from {
            segments.extend(window(ring.segments(), 0.0, to, tol)?);
        }
        paths.push(Contour2::new(segments, false, tol)?);
    }
    Ok(paths)
}

fn rough_pass(
    profile: &Contour,
    boundary: &Boundary,
    ctx: &PatternCtx<'_>,
    ring: &Ring,
    access: Contour2,
    depth: f64,
    feed: f64,
    tol: f64,
    radius: f64,
    tabs: Option<&Tabs>,
    fixed_site_tolerance: Option<f64>,
    starts: RampStarts<'_>,
    above: Option<f64>,
    clear_above: Option<f64>,
) -> Result<Pass, PlanError> {
    let error =
        |message: String| profile.error(ctx, PlanErrorKind::ToleranceNotAchievable, &message);
    let closed = access.is_closed();
    let mut path = if let Some(tabs) = tabs.filter(|tabs| depth < profile.floor + tabs.height) {
        let tab_error = |error| boundary.tab_error(ctx, depth, MetricFrame::IDENTITY, error);
        let placement = if let super::TabPlacement::Positions(positions) = &tabs.placement
            && let Some(fitting_share) = fixed_site_tolerance
        {
            project_fixed_tab_sites(
                &ring.source,
                &ring.path,
                positions,
                MetricFrame::IDENTITY,
                ring.distance,
                fitting_share,
                tol,
            )
            .map_err(tab_error)?
        } else if let super::TabPlacement::Positions(positions) = &tabs.placement {
            super::TabPlacement::ArcLengths(
                chipwise_geom::plane2d::tab_positions_on_path(
                    &ring.source,
                    &ring.path,
                    positions,
                    tabs.width / 2.0,
                    ring.distance + tol,
                    tol,
                )
                .map_err(tab_error)?,
            )
        } else {
            tabs.placement.clone()
        };
        let (contour, tabs) = tabs
            .for_ring(&access, profile.floor, depth, radius, tol, placement)
            .map_err(tab_error)?;
        let mut passes = ContourPath {
            contour,
            depth,
            tabs,
        }
        .generate(ctx)?;
        let Pass::Chart { path, .. } = passes.remove(0) else {
            unreachable!()
        };
        path
    } else {
        ChartPath::new(access.segments().to_vec())
    };
    let intents = path
        .intent
        .get_or_insert_with(|| vec![SegmentIntent::default(); path.segments.len()]);
    for intent in intents {
        if intent.kind.is_none() || intent.kind == Some(MoveKind::Cut) {
            intent.feed = Some(Feed::PerMinute(feed));
        }
    }
    if closed {
        let top = starts.height(ctx, &path, depth, tol, above, clear_above);
        add_ramp(&mut path, depth, top, starts.slope, tol).map_err(|e| error(e.to_string()))?;
    }
    Ok(Pass::Chart {
        info: PassInfo {
            prepared_entry: true,
            ..PassInfo::cut(0, depth)
        },
        path,
        projection: Some(Projection::CheckOnlyAnalytic),
    })
}

fn window(segments: &[Seg2], from: f64, to: f64, tol: f64) -> Result<Vec<Seg2>, Plane2dError> {
    Ok(window_ranges(segments, from, to, tol)?
        .into_iter()
        .map(|(_, _, segment)| segment)
        .collect())
}

fn window_ranges(
    segments: &[Seg2],
    from: f64,
    to: f64,
    tol: f64,
) -> Result<Vec<(usize, f64, Seg2)>, Plane2dError> {
    let mut result = Vec::new();
    let mut start = 0.0;
    for (index, &segment) in segments.iter().enumerate() {
        let length = segment.length();
        let end = start + length;
        let a = from.max(start);
        let b = to.min(end);
        if b > a {
            let a = if a - start <= tol {
                0.0
            } else {
                (a - start) / length
            };
            let b = if end - b <= tol {
                1.0
            } else {
                (b - start) / length
            };
            // Only discard short trimmed fragments at the window boundaries.
            // Whole segments can be short tab transitions and must remain connected.
            let whole_segment = a == 0.0 && b == 1.0;
            if b > a && (whole_segment || (b - a) * length > tol) {
                result.push((index, b, segment.subsegment(a, b, tol)?));
            }
        }
        start = end;
    }
    Ok(result)
}

/// How far the cutter cylinder asked about at a ramp's start is grown
/// beyond the cutter, sideways and downward: the room the linker wants
/// round an entry before it calls it proved.
const RAMP_START_ROOM_MM: f64 = 0.5;
/// The lowest a ramp starts above the stock's top, and the step by which a
/// start that is not proved clear is raised.
const RAMP_START_LIFT_MM: f64 = 0.5;
const RAMP_START_STEP_MM: f64 = 0.25;

/// Where a ramp onto a pass starts.
///
/// Above the top the profile was given is open air over the whole blank,
/// and an entry there needs no proof against the stock. When the stock
/// stands lower than that, a ramp from up there comes down through air at
/// ramp feed. So a ramp starts just above the stock when the stock itself
/// says the cutter is clear where the ramp would start: the lowest height,
/// from half a millimetre above the stock's top in quarter-millimetre
/// steps, at which the stock proves the cutter's cylinder empty from there
/// up to the open air. The linker still judges the entry; when it finds
/// none, the profile is planned again with open starts.
#[derive(Clone, Copy)]
struct RampStarts<'a> {
    /// Above the top the profile was given.
    open: f64,
    /// The stock's own top, when it stands below the given top.
    stock_top: Option<f64>,
    /// Set when a ramp is started low. `None` keeps every start open.
    low_entry: Option<&'a AtomicBool>,
    /// Ramp descent per mm along the ring.
    slope: f64,
}

impl RampStarts<'_> {
    /// `above` is the depth this same ring was last cut to all the way
    /// round, if it was. The ramp then starts just above that floor, in
    /// the slot the cutter left: the tool has been everywhere along the
    /// ring at that depth, which is all the proof the linker asks for.
    fn height(
        &self,
        ctx: &PatternCtx<'_>,
        path: &ChartPath,
        depth: f64,
        tol: f64,
        above: Option<f64>,
        clear_above: Option<f64>,
    ) -> f64 {
        if let (Some(above), Some(low_entry)) = (above, self.low_entry) {
            let height = above + RAMP_START_LIFT_MM;
            if height < self.open - RAMP_START_STEP_MM {
                low_entry.store(true, Ordering::Relaxed);
                return height;
            }
        }
        // `clear_above` is a depth above which this ring had no stock
        // within its reach, which can be well below the stock's top
        // elsewhere. The stock is still asked about the start itself.
        let lowest = match (self.stock_top, clear_above) {
            (Some(top), Some(clear)) => Some(top.min(clear)),
            (top, clear) => top.or(clear),
        };
        let (Some(lowest), Some(low_entry), Some(stock)) = (lowest, self.low_entry, ctx.stock)
        else {
            return self.open;
        };
        let radius = ctx.cutter.profile().max_radius() + RAMP_START_ROOM_MM;
        let mut height = lowest + RAMP_START_LIFT_MM;
        // A start within a step of the open one gains nothing.
        while height < self.open - RAMP_START_STEP_MM {
            let clear = ramp_start(path, depth, height, self.slope, tol).is_some_and(|at| {
                let (Ok(low), Ok(high)) = (
                    ctx.chart.lift(at, height - RAMP_START_ROOM_MM),
                    ctx.chart.lift(at, self.open),
                ) else {
                    return false;
                };
                let column = Region::Cylinder {
                    start: low.point,
                    end: high.point,
                    radius,
                };
                stock.proves_clear(&column, 0.0)
            });
            if clear {
                low_entry.store(true, Ordering::Relaxed);
                return height;
            }
            height += RAMP_START_STEP_MM;
        }
        self.open
    }
}

/// The ramp angle of a profile that sets none.
pub const DEFAULT_RAMP_ANGLE_DEG: f64 = 8.0;

/// How far along its ring a ramp travels to come down `rise` at `slope`
/// mm of descent per mm along.
fn ramp_travel(rise: f64, slope: f64) -> f64 {
    rise / slope
}

/// The chart point at which [add_ramp] starts a ramp from `top`.
fn ramp_start(path: &ChartPath, depth: f64, top: f64, slope: f64, tol: f64) -> Option<Point2> {
    let start_depth = path.depths.as_ref().map_or(depth, |depths| depths[0]);
    let length = path.segments.iter().map(|seg| seg.length()).sum::<f64>();
    let travel = ramp_travel(top - start_depth, slope);
    let ramp = window_ranges(&path.segments, length - travel % length, length, tol).ok()?;
    // A ramp of whole turns starts where the ring does.
    Some(match ramp.first() {
        Some((_, _, first)) => first.from(),
        None => path.segments.first()?.from(),
    })
}

/// Lower the tool along the same ring before the level cut. On roughing
/// levels all earlier axial layers of this exact cutter track have been swept.
fn add_ramp(
    path: &mut ChartPath,
    depth: f64,
    top: f64,
    slope: f64,
    tol: f64,
) -> Result<(), Plane2dError> {
    let start_depth = path.depths.as_ref().map_or(depth, |depths| depths[0]);
    let rise = top - start_depth;
    let length = path.segments.iter().map(|seg| seg.length()).sum::<f64>();
    let travel = ramp_travel(rise, slope);
    let turns = (travel / length).floor() as usize;
    if turns > 256 {
        return Err(Plane2dError::Resolution("Contour ramp exceeds 256 turns"));
    }
    let mut ramp = window_ranges(&path.segments, length - travel % length, length, tol)?;
    let full_ring = || {
        path.segments
            .iter()
            .copied()
            .enumerate()
            .map(|(i, segment)| (i, 1.0, segment))
    };
    for _ in 0..turns {
        ramp.extend(full_ring());
    }
    if ramp.is_empty() {
        ramp.extend(full_ring());
    }
    let ramp_len = ramp.iter().map(|(_, _, seg)| seg.length()).sum::<f64>();
    let mut heights = vec![top];
    let mut along = 0.0;
    for &(index, fraction, segment) in &ramp {
        along += segment.length();
        let nominal = path.depths.as_ref().map_or(depth, |depths| {
            depths[index] + (depths[index + 1] - depths[index]) * fraction
        });
        heights.push((top - rise * along / ramp_len).max(nominal));
    }
    heights.pop();
    heights.extend(
        path.depths
            .take()
            .unwrap_or_else(|| vec![depth; path.segments.len() + 1]),
    );
    let mut intents = vec![
        SegmentIntent {
            kind: Some(MoveKind::Ramp),
            feed: None
        };
        ramp.len()
    ];
    intents.extend(
        path.intent
            .take()
            .unwrap_or_else(|| vec![SegmentIntent::default(); path.segments.len()]),
    );
    let segments = ramp
        .into_iter()
        .map(|(_, _, segment)| segment)
        .chain(path.segments.drain(..))
        .collect();
    *path = ChartPath {
        segments,
        depths: Some(heights),
        intent: Some(intents),
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_offsets_keep_corner_cuts_without_circling_the_blank_in_air() {
        let tol = 0.0001;
        let stock = Region2::rectangle(Point2::splat(-38.0), Point2::splat(38.0)).unwrap();
        let part = Region2::rectangle(Point2::splat(-35.0), Point2::splat(35.0)).unwrap();
        let paths = |distance| {
            let offset = part
                .offset(distance, OffsetOptions { tolerance_mm: tol })
                .unwrap();
            clip_ring(&offset.region.components()[0].outer, &stock, 3.3, tol, true).unwrap()
        };
        // A 3 mm cutter radius plus 0.3 mm entry clearance. Even at
        // the corners the stock projects only 3 * sqrt(2) mm past the part.
        assert!(paths(8.0).is_empty());
        let corners = paths(6.8);
        assert_eq!(corners.len(), 4);
        for corner in corners {
            assert!(!corner.is_closed());
            assert!(corner.length() < 15.0);
            let point = corner.segments()[0].from();
            assert!(point.abs().min_element() > 32.0);
        }
        let engaged = paths(5.0);
        assert_eq!(engaged.len(), 1);
        assert!(engaged[0].is_closed());
    }
}

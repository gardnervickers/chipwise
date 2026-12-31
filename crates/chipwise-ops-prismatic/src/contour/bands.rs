//! Finish pocket walls, island walls and shoulders on a fixed planar setup.

use std::sync::OnceLock;

use chipwise_camcore::{
    chart::StandardChart,
    link::{FinishStockLimits, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point2, Point3, RemovalCylinder, plane2d::Seg2, removal::RemovalVolumes,
    tolerance::ToleranceStage,
};

use super::{
    Boundary, Compensation, Contour, Direction, Finishing, MAX_PASSES, Ordering, ProfileMode, Side,
};
use crate::floor::check_axis;

/// A single continuous wall and its setup-local axial extent.
#[derive(Debug, Clone, PartialEq)]
pub struct WallBand {
    /// A pocket loop offsets inside, an island loop outside, and an open
    /// shoulder toward its cleared side.
    pub boundary: Boundary,
    /// Top of the selected wall in setup Z.
    pub top: f64,
    /// Deepest tool-tip Z in the chart, already including floor clearance.
    pub cut_z: f64,
    /// Radial offset retained on every pass for an uncertain wall guide.
    pub mesh_reserve_mm: f64,
}

/// Fixed-axis wall finishing settings in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallOptions {
    /// Maximum axial increment when full-depth finishing is unavailable.
    pub stepdown_mm: f64,
    /// Radial stock to remove above the finish offset and the band reserve.
    pub radial_allowance_mm: f64,
    /// Maximum standing wall stock and programmed radial increment.
    pub max_radial_stock_mm: f64,
    /// Intended radial stock left by final and spring passes, before mesh reserve.
    pub final_offset_mm: f64,
    /// Usable cutting length along the tool axis.
    pub flute_length_mm: f64,
    /// Use the whole wall depth in one level if the flute length allows it.
    pub full_depth: bool,
    /// Repeat the final radial contour at every axial level, or only at
    /// the floor when separate finishing passes are requested.
    pub spring_pass: bool,
    /// Travel relative to the retained wall.
    pub direction: Direction,
    /// Nominal radius of the checked tangent leads.
    pub lead_radius_mm: f64,
    /// Thickest floor stock allowed under the cutter. A floor finish with a
    /// larger cutter leaves such a skin beside the wall; the pass cuts it.
    pub floor_skin_mm: f64,
    /// Distance a closed last pass cuts past its start before leading out.
    pub overlap_mm: f64,
    /// Where closed walls start, as the point of each wall nearest this
    /// chart coordinate. `None` prefers the longest segment's midpoint and
    /// permits the linker to seek a clearer start on an independent loop.
    pub start: Option<Point2>,
}

/// Planned passes for one wall band, before fixture trim.
#[derive(Debug, Clone, PartialEq)]
pub struct WallBandReport {
    /// Additional mesh protection programmed on final and spring passes.
    pub mesh_reserve_mm: f64,
    /// Distinct setup Z levels, deepest last.
    pub axial_depths_mm: Vec<f64>,
    /// Most contours at any axial level, including finishing and spring passes.
    pub radial_passes_per_level: usize,
    /// Largest increment between adjacent levels, measured from the wall top.
    pub max_stepdown_mm: f64,
    /// Tangent corner loops inserted before reaching a sharp junction.
    pub corner_loops: usize,
    /// Total contours prepared for this band.
    pub passes: usize,
}

/// Geometric planning readouts. Read these alongside the pipeline trim result.
#[derive(Debug, Clone, PartialEq)]
pub struct WallReport {
    /// Readouts in input band order.
    pub bands: Vec<WallBandReport>,
    /// Geometry that the cutter cannot reach at the final allowance.
    pub leftovers: Vec<WallLeftover>,
}

/// Residual wall material predicted from the compensated pattern before fixture trim.
#[derive(Debug, Clone, PartialEq)]
pub struct WallLeftover {
    /// Zero-based input band index.
    pub band: usize,
    /// Witness in chart XY and depth at the deepest requested level.
    pub at: Point3,
    /// The tool-radius fillet at this corner, when known. Unreachable
    /// bands fail pattern generation before this report is published.
    pub corner: Option<CornerFillet>,
}

/// Cutter envelope at a concave wall corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerFillet {
    /// Radius left by the cutter.
    pub radius_mm: f64,
    /// Distance from the nominal corner witness to the swept cutter edge.
    pub remaining_mm: f64,
}

/// Finish fixed-axis walls using the compensated contour generator.
pub struct BandedContour {
    bands: Vec<WallBand>,
    modeled_bores: Vec<RemovalCylinder>,
    floor_skins: Option<Vec<f64>>,
    options: WallOptions,
    finishing: Option<Finishing>,
    compensation: Compensation,
    cleanup: Vec<usize>,
    radial_preparation: bool,
    radial_step_limits_mm: Option<Vec<f64>>,
    report: OnceLock<WallReport>,
}

impl BandedContour {
    /// Construct a wall operation. The pattern validates settings during planning.
    pub const fn new(bands: Vec<WallBand>, options: WallOptions) -> Self {
        Self {
            bands,
            modeled_bores: Vec::new(),
            floor_skins: None,
            options,
            finishing: None,
            compensation: Compensation::Computer,
            cleanup: Vec::new(),
            radial_preparation: true,
            radial_step_limits_mm: None,
            report: OnceLock::new(),
        }
    }

    /// Finite, model-proven openings supplied by the host. The cutting edge
    /// may touch their walls despite chords in the part's clearance mesh.
    pub fn with_modeled_bores(mut self, bores: Vec<RemovalCylinder>) -> Self {
        self.modeled_bores = bores;
        self
    }

    /// Supply a floor stock cap for each input band in band order.
    /// The shared linker applies each cap within the operation's finish limits.
    pub fn with_floor_skin_by_band(mut self, floor_skins: Vec<f64>) -> Self {
        self.floor_skins = Some(floor_skins);
        self
    }

    /// Reserve stock through the stepdowns for additional radial passes
    /// at the floor, as in [Contour]. Spring follows the final pass.
    pub const fn with_finishing(mut self, finishing: Option<Finishing>) -> Self {
        self.finishing = finishing;
        self
    }

    /// Request the same nominal offsets with computer or wear compensation.
    pub const fn with_compensation(mut self, compensation: Compensation) -> Self {
        self.compensation = compensation;
        self
    }

    /// Choose whether to divide the incoming radial allowance into
    /// preparation passes. Stock checks still apply to each commanded cut.
    pub const fn with_radial_preparation(mut self, enabled: bool) -> Self {
        self.radial_preparation = enabled;
        self
    }

    /// Limit preparation increments without changing the stock check or
    /// the spacing of explicitly requested finishing passes.
    pub fn with_radial_step_limit(mut self, limit_mm: f64) -> Self {
        self.radial_step_limits_mm = Some(vec![limit_mm; self.bands.len()]);
        self
    }

    /// Limit only the wall runs that need smaller preparation cuts.
    pub fn with_radial_step_limits(mut self, limits: Vec<f64>) -> Self {
        self.radial_step_limits_mm = Some(limits);
        self
    }

    /// Trial local preparation only in the indicated wall runs. The caller
    /// must check the resulting path against the incoming stock and scene.
    pub fn with_corner_cleanup(mut self, bands: Vec<usize>) -> Self {
        self.cleanup = bands;
        self
    }

    /// Report the first successful pattern generation.
    pub fn report(&self) -> Option<&WallReport> {
        self.report.get()
    }

    /// Use checked tangent approaches from air and immutable incoming stock.
    pub fn link_options(&self) -> LinkOptions {
        let arc = LeadStyle::TangentArc {
            radius: self.options.lead_radius_mm,
            vertical: false,
        };
        let line = LeadStyle::TangentLine {
            length: self.options.lead_radius_mm,
        };
        // Wear transitions require a straight section in the cutting plane.
        let leads = match self.compensation {
            Compensation::Computer => vec![arc, line],
            Compensation::Wear => vec![line],
        };
        LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                // A cutter-width slot has room for tangential travel along its
                // centerline, but no room to turn a lateral arc at the mouth.
                inbound: leads.clone(),
                outbound: leads,
                side: self.options.direction.clear_side(),
                require_lateral: true,
                cutting: true,
                at_run_ends: false,
            },
            stock: chipwise_camcore::link::StockOptions {
                linking: StockLinking::Incoming,
                local_clearance: true,
                finish: Some(FinishStockLimits {
                    // Beyond the floor skin, only the operation tolerance is
                    // available for axial stock.
                    max_depth_mm: self.options.floor_skin_mm,
                    skin_mm: self.options.floor_skin_mm,
                    max_width_mm: self.options.max_radial_stock_mm,
                }),
                finish_wall: true,
                // The exact fed approach and withdrawal can start near the floor.
                // Inter-piece travel still uses the raised stock clearance plane.
                margin: 0.0,
                ..Default::default()
            },
            schedule: chipwise_camcore::link::ScheduleOptions {
                ordering: OrderingMode::AsPrepared,
                allow_reseam: self.options.start.is_none() && self.options.overlap_mm == 0.0,
                ..Default::default()
            },
            entry: chipwise_camcore::link::EntryOptions {
                styles: Vec::new(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn contour(&self, guide: Boundary, band: &WallBand) -> Contour {
        let height = band.top - band.cut_z;
        let stepdown = if self.options.full_depth {
            height
        } else {
            self.options.stepdown_mm.min(self.options.flute_length_mm)
        };
        Contour {
            boundaries: vec![guide],
            top: band.top,
            floor: band.cut_z,
            stepdown,
            radial_stock: self.options.final_offset_mm + band.mesh_reserve_mm,
            direction: self.options.direction,
            finishing: self.finishing,
            spring_pass: self.options.spring_pass,
            tabs: None,
            ordering: Ordering::ByLoop,
            compensation: self.compensation,
            overlap: self.options.overlap_mm,
        }
    }

    fn plan_bands(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message| pattern_error(ctx, None, PlanErrorKind::InvalidInput, message);
        let options = self.options;
        if !matches!(ctx.chart.standard(), Some(StandardChart::Plane(_))) {
            return Err(pattern_error(
                ctx,
                None,
                PlanErrorKind::UnsupportedChart,
                "Wall finishing requires a planar setup with a fixed axis.",
            ));
        }
        if self.bands.is_empty() {
            return Err(invalid(
                "Select a pocket wall, island wall, or shoulder to finish.",
            ));
        }
        if self.floor_skins.as_ref().is_some_and(|skins| {
            skins.len() != self.bands.len()
                || skins.iter().any(|skin| !skin.is_finite() || *skin < 0.0)
        }) {
            return Err(invalid(
                "Supply a finite, nonnegative floor skin for every wall band.",
            ));
        }
        if ![
            options.stepdown_mm,
            options.max_radial_stock_mm,
            options.flute_length_mm,
            options.lead_radius_mm,
        ]
        .into_iter()
        .all(|value| value.is_finite() && value > 0.0)
            || self.radial_step_limits_mm.as_ref().is_some_and(|limits| {
                limits.len() != self.bands.len()
                    || limits
                        .iter()
                        .any(|value| !value.is_finite() || *value <= 0.0)
            })
            || ![
                options.radial_allowance_mm,
                options.floor_skin_mm,
                options.overlap_mm,
                options.final_offset_mm,
            ]
            .into_iter()
            .chain(self.bands.iter().map(|band| band.mesh_reserve_mm))
            .all(|value| value.is_finite() && value >= 0.0)
        {
            return Err(invalid(
                "Supply positive stepdown, radial stock limit, flute length and lead radius, and nonnegative allowances.",
            ));
        }
        let CutterShape::Flat { diameter } = *ctx.cutter.shape() else {
            return Err(invalid("Wall finishing requires a flat end mill."));
        };
        let radius = diameter / 2.0;
        if options.max_radial_stock_mm + ctx.tolerance.total() >= radius {
            return Err(invalid(
                "Use a radial stock limit smaller than the cutter radius by at least the planning tolerance.",
            ));
        }
        if self
            .finishing
            .is_some_and(|finish| finish.stepover > options.max_radial_stock_mm)
        {
            return Err(invalid(
                "The finishing stepover exceeds the radial stock limit.",
            ));
        }
        let mut passes = Vec::new();
        let mut reports = Vec::with_capacity(self.bands.len());
        let mut leftovers = Vec::new();
        for (band_index, band) in self.bands.iter().enumerate() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let boundary = &band.boundary;
            let floor = band.cut_z;
            let height = band.top - floor;
            if !height.is_finite() || height <= 0.0 || boundary.side == Side::On {
                return Err(invalid(
                    "Supply a wall with a known clear side and a top above its floor clearance.",
                ));
            }
            if options.full_depth && height > options.flute_length_mm + 1e-7 {
                return Err(invalid(&format!(
                    "Full-depth wall finishing needs {height:.2} mm of axial engagement, but the selected tool has {:.2} mm of usable flute length. Enable multiple depths or select a cutter with sufficient reach.",
                    options.flute_length_mm,
                )));
            }
            let seam_tolerance = ctx.tolerance.share(ToleranceStage::Fitting) / 8.0;
            let guide = if boundary.contour.is_closed() {
                let seam = options.start.unwrap_or_else(|| {
                    boundary
                        .contour
                        .segments()
                        .iter()
                        .max_by(|a, b| a.length().total_cmp(&b.length()))
                        .expect("validated nonempty contour")
                        .point_at(0.5)
                });
                boundary
                    .clone()
                    .with_start_near(seam, seam_tolerance)
                    .map_err(|error| {
                        pattern_error(
                            ctx,
                            Some((seam, floor)),
                            PlanErrorKind::InvalidInput,
                            error.to_string(),
                        )
                    })?
            } else {
                boundary.clone()
            };
            let profile = self.contour(guide, band);
            let mut prepared = profile
                .prepare_profile(
                    ctx,
                    ProfileMode::Band {
                        allowance: if self.radial_preparation {
                            options.radial_allowance_mm
                        } else {
                            0.0
                        },
                        max_step: self
                            .radial_step_limits_mm
                            .as_ref()
                            .map_or(options.max_radial_stock_mm, |steps| {
                                steps[band_index].min(options.max_radial_stock_mm)
                            }),
                    },
                    MAX_PASSES - passes.len(),
                )?
                .passes;
            let mut depths = Vec::new();
            let mut max_radial_passes = 0;
            for group in prepared.chunk_by(|a, b| a.info().depth == b.info().depth) {
                depths.push(group[0].info().depth);
                max_radial_passes = max_radial_passes.max(group.len());
            }
            let mut corner_loops = 0;
            if self.cleanup.contains(&band_index)
                && self.compensation == Compensation::Computer
                && !matches!(options.direction, Direction::BothWays { .. })
                && max_radial_passes == 1
                && options.overlap_mm == 0.0
            {
                for pass in &mut prepared {
                    if let Pass::Chart { path, .. } = pass
                        && path.depths.is_none()
                        && path.intent.is_none()
                    {
                        corner_loops += corner_cleanup(
                            &mut path.segments,
                            options.direction == Direction::Climb,
                            options.radial_allowance_mm,
                            radius,
                            ctx.tolerance.total(),
                        );
                    }
                }
            }
            leftovers.extend(corner_leftovers(
                boundary,
                floor,
                band_index,
                radius,
                ctx.tolerance.total(),
                &prepared,
            ));
            reports.push(WallBandReport {
                corner_loops,
                mesh_reserve_mm: band.mesh_reserve_mm,
                max_stepdown_mm: height / depths.len() as f64,
                axial_depths_mm: depths,
                radial_passes_per_level: max_radial_passes,
                passes: prepared.len(),
            });
            for mut pass in prepared {
                if let Pass::Chart { info, .. } = &mut pass {
                    info.id = passes.len() as u32;
                    info.finish_axial_limit_mm =
                        self.floor_skins.as_ref().map(|skins| skins[band_index]);
                }
                passes.push(pass);
            }
        }
        let _ = self.report.set(WallReport {
            bands: reports,
            leftovers,
        });
        Ok(passes)
    }
}

impl Pattern for BandedContour {
    fn authorized_removal(&self, _ctx: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
        Ok(RemovalVolumes::from_cylinders(self.modeled_bores.clone()))
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.plan_bands(ctx)
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        _env: &PlanEnv<'_>,
        _scheduling: Option<chipwise_camcore::pattern::SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        Some(check_axis(ctx, job).and_then(|()| self.plan_bands(ctx)))
    }
}

/// A full tangent circle peels the inside turn, then rejoins the
/// original straight at the same point and heading. Keep the entire
/// finish stroke. Ignore smooth turns, short lands and crowded guides.
fn corner_cleanup(
    segments: &mut Vec<Seg2>,
    left: bool,
    stock: f64,
    radius: f64,
    tol: f64,
) -> usize {
    if stock <= tol || stock >= radius {
        return 0;
    }
    let mut output = Vec::new();
    let mut count = 0;
    for (i, &segment) in segments.iter().enumerate() {
        output.push(segment);
        let (Seg2::Line { from, to }, Some(&Seg2::Line { to: end, .. })) =
            (segment, segments.get(i + 1))
        else {
            continue;
        };
        let Some(a) = (to - from).try_normalize() else {
            continue;
        };
        let Some(b) = (end - to).try_normalize() else {
            continue;
        };
        let turn = a.perp_dot(b);
        if (turn > 0.) != left || turn.abs() < 1e-6 {
            continue;
        }
        // Split the radial skin in half along the angle bisector.
        // The arc retreats r * (sec(turn/2) - 1) from the vertex.
        let cos_half = (0.5 * (1. + a.dot(b))).clamp(0., 1.).sqrt();
        let r = stock * 0.5 * cos_half / (1. - cos_half);
        if r <= tol || r > radius {
            continue;
        }
        let setback = r * turn.abs() / (2. * cos_half * cos_half);
        if setback + tol >= (to - from).length().min((end - to).length()) {
            continue;
        }
        let start = to - setback * a;
        let center = start + a.perp() * r.copysign(turn);
        if segments.iter().enumerate().any(|(j, other)| {
            j != i && j != i + 1 && other.closest_point(center).distance(center) <= r + tol
        }) {
            continue;
        }
        output.pop();
        output.push(Seg2::Line { from, to: start });
        output.push(Seg2::Arc {
            from: start,
            to: start,
            center,
            ccw: left,
        });
        output.push(Seg2::Line { from: start, to });
        count += 1;
    }
    if count > 0 {
        *segments = output;
    }
    count
}

fn corner_leftovers(
    boundary: &Boundary,
    depth: f64,
    band: usize,
    radius: f64,
    tolerance: f64,
    passes: &[Pass],
) -> Vec<WallLeftover> {
    let contour = &boundary.contour;
    let clear_left = if contour.is_closed() {
        (contour.signed_area() > 0.0) == (boundary.side == Side::Inside)
    } else {
        boundary.side == Side::Inside
    };
    let mut leftovers = Vec::new();
    let mut record = |at: Point2| {
        let remaining_mm = passes
            .iter()
            .rev()
            .take_while(|pass| pass.info().depth == depth)
            .filter_map(|pass| match pass {
                Pass::Chart { path, .. } => Some(&path.segments),
                _ => None,
            })
            .flatten()
            .map(|segment| segment.closest_point(at).distance(at) - radius)
            .fold(f64::INFINITY, f64::min);
        if remaining_mm > tolerance {
            leftovers.push(WallLeftover {
                band,
                at: at.extend(depth),
                corner: Some(CornerFillet {
                    radius_mm: radius,
                    remaining_mm,
                }),
            });
        }
    };
    let segments = contour.segments();
    for &segment in segments {
        if let Seg2::Arc {
            from, center, ccw, ..
        } = segment
            && ccw == clear_left
            && from.distance(center) < radius
        {
            record(segment.point_at(0.5));
        }
    }
    let joints = segments.windows(2).map(|pair| (pair[0], pair[1])).chain(
        contour
            .is_closed()
            .then(|| (segments[segments.len() - 1], segments[0])),
    );
    for (from, to) in joints {
        let (Ok(incoming), Ok(outgoing)) = (from.tangent_at(1.0), to.tangent_at(0.0)) else {
            continue;
        };
        let a = incoming.get();
        let b = outgoing.get();
        let bend = a.perp_dot(b);
        if (clear_left && bend <= 0.0) || (!clear_left && bend >= 0.0) {
            continue;
        }
        if bend.abs() > 1e-7 {
            record(from.to());
        }
    }
    leftovers
}

fn pattern_error(
    ctx: &PatternCtx<'_>,
    at: Option<(Point2, f64)>,
    kind: PlanErrorKind,
    message: impl Into<String>,
) -> PlanError {
    let location =
        at.and_then(|(point, depth)| ctx.chart.lift(point, depth).ok().map(|at| at.point));
    PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::chart::PlaneChart;
    use chipwise_cutter::Cutter;
    use chipwise_geom::{
        Point3, Rigid, glam::DQuat, plane2d::Contour2, tolerance::ToleranceBudget,
    };
    use chipwise_toolpath::OpId;

    use super::*;

    fn wall(boundary: Boundary, change: impl FnOnce(&mut WallOptions)) -> BandedContour {
        let mut options = WallOptions {
            stepdown_mm: 1.1,
            radial_allowance_mm: 0.6,
            max_radial_stock_mm: 0.35,
            final_offset_mm: 0.,
            flute_length_mm: 3.0,
            full_depth: false,
            spring_pass: true,
            direction: Direction::Climb,
            lead_radius_mm: 0.8,
            floor_skin_mm: 0.0,
            overlap_mm: 0.0,
            start: None,
        };
        change(&mut options);
        BandedContour::new(
            vec![WallBand {
                mesh_reserve_mm: 0.0,
                boundary,
                top: 0.0,
                cut_z: -2.10,
            }],
            options,
        )
    }

    fn plan(wall: &BandedContour) -> Result<Vec<Pass>, PlanError> {
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        wall.generate(&PatternCtx {
            op: &OpId("test-wall".into()),
            chart: &chart,
            region: None,
            stock: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            depth: -2.10,
            cancellation: &Default::default(),
        })
    }

    fn open_boundary() -> Boundary {
        Boundary {
            contour: Contour2::from_bulges(&[[0.0, 0.0, 0.0], [6.0, 0.0, 0.0]], false, 0.0)
                .unwrap(),
            side: Side::Outside,
        }
    }

    #[test]
    fn local_preparation_preserves_the_exact_turn_and_rejoins_tangentially() {
        for (out, left, stock) in [
            (Point2::new(0., 5.), true, 0.3),
            (Point2::new(3., -5.), false, 0.5),
        ] {
            let origin = Point2::new(-4., 0.);
            let mut path = vec![
                Seg2::Line {
                    from: origin,
                    to: Point2::ZERO,
                },
                Seg2::Line {
                    from: Point2::ZERO,
                    to: out,
                },
            ];
            let exit = path[1];
            assert_eq!(corner_cleanup(&mut path, left, stock, 3., 0.01), 1);
            assert_eq!(path.len(), 4);
            let Seg2::Arc {
                from,
                to,
                center,
                ccw,
            } = path[1]
            else {
                panic!("missing corner circle")
            };
            assert_eq!(from, to);
            assert_eq!(ccw, left);
            assert_eq!(path[0].from(), origin);
            assert_eq!(path[2].to(), Point2::ZERO);
            assert_eq!(path[3], exit);
            for pair in path[..3].windows(2) {
                assert_eq!(pair[0].to(), pair[1].from());
                assert!(
                    pair[0]
                        .tangent_at(1.)
                        .unwrap()
                        .get()
                        .dot(pair[1].tangent_at(0.).unwrap().get())
                        > 1. - 1e-10
                );
            }
            let r = center.distance(from);
            assert!((center.length() - r - stock * 0.5).abs() < 1e-10);
            assert!((exit.closest_point(center).distance(center) - r).abs() < 1e-10);
        }
    }

    #[test]
    fn no_loop_on_convex_turn_short_land_or_crowded_channel() {
        for (left, points) in [
            (false, vec![(-3., 0.), (0., 0.), (0., 3.)]),
            (true, vec![(-0.1, 0.), (0., 0.), (0., 3.)]),
            (true, vec![(-3., 0.), (0., 0.), (0., 0.6), (-3., 0.6)]),
        ] {
            let mut path: Vec<_> = points
                .windows(2)
                .map(|p| Seg2::Line {
                    from: p[0].into(),
                    to: p[1].into(),
                })
                .collect();
            let before = path.clone();
            assert_eq!(corner_cleanup(&mut path, left, 0.3, 3., 0.01), 0);
            assert_eq!(path, before);
        }
    }

    #[test]
    fn wall_increments_start_inside_the_allowance_and_only_repeat_for_spring() {
        for (stock, count) in [(0., 1), (0.15, 1), (0.35, 1), (0.36, 2), (0.91, 3)] {
            for spring in [false, true] {
                let pattern = wall(open_boundary(), |options| {
                    options.full_depth = true;
                    options.radial_allowance_mm = stock;
                    options.spring_pass = spring;
                });
                let passes = plan(&pattern).unwrap();
                assert_eq!(passes.len(), count + usize::from(spring), "{stock}");
                let mut previous = stock;
                for (i, pass) in passes.iter().enumerate() {
                    let Pass::Chart { path, .. } = pass else {
                        panic!("expected a chart pass");
                    };
                    let remaining = path.segments[0].from().y.abs() - 1.;
                    let increment = previous - remaining;
                    if stock > 0. && i < count {
                        assert!(increment > 0. && increment <= 0.35 + 1e-9);
                    } else {
                        assert!(increment.abs() < 1e-9);
                    }
                    if i + 1 >= count {
                        assert!(remaining.abs() < 1e-9);
                    }
                    previous = remaining;
                }
            }
        }
    }

    #[test]
    fn finishes_radially_at_each_depth_and_honours_cut_direction() {
        for direction in [Direction::Climb, Direction::Conventional] {
            let wall = wall(open_boundary(), |options| options.direction = direction);
            let passes = plan(&wall).unwrap();
            let bands = &wall.report().unwrap().bands;
            assert_eq!(bands.len(), 1);
            assert_eq!(bands[0].passes, 6);
            assert_eq!(bands[0].radial_passes_per_level, 3);
            assert!((bands[0].max_stepdown_mm - 1.05).abs() < 1e-10);
            for (index, (pass, y)) in passes
                .iter()
                .zip([-1.3, -1.0, -1.0].into_iter().cycle())
                .enumerate()
            {
                let Pass::Chart { info, path, .. } = pass else {
                    panic!("expected compensated chart pass")
                };
                assert_eq!(info.id as usize, index);
                let z = if index < 3 { -1.05 } else { -2.10 };
                assert!((info.depth - z).abs() < 1e-10);
                let segment = path.segments[0];
                assert!((segment.from().y - y).abs() < 1e-8);
                assert_eq!(
                    segment.to().x < segment.from().x,
                    direction == Direction::Climb
                );
            }
        }
    }

    #[test]
    fn explicit_finish_reserves_the_wall_through_stepdowns_and_wears_only_on_finish() {
        use chipwise_toolpath::CompensationSide;

        let mut pattern = wall(open_boundary(), |options| {
            options.radial_allowance_mm = 0.9;
            options.final_offset_mm = 0.04;
            options.direction = Direction::Conventional;
        })
        .with_floor_skin_by_band(vec![0.1])
        .with_finishing(Some(Finishing {
            count: 2,
            stepover: 0.15,
        }))
        .with_compensation(Compensation::Wear);
        pattern.bands[0].mesh_reserve_mm = 0.01;
        let links = pattern.link_options();
        assert_eq!(links.stock.finish.unwrap().max_width_mm, 0.35);
        for leads in [links.leads.inbound, links.leads.outbound] {
            assert!(matches!(leads.as_slice(), [LeadStyle::TangentLine { .. }]));
        }
        let passes = plan(&pattern).unwrap();
        // Take 0.6 in two increments at each depth, then two 0.15 mm
        // passes and one spring pass at full depth. Keep both offsets.
        let stock = [0.6, 0.3, 0.6, 0.3, 0.15, 0.0, 0.0];
        assert_eq!(passes.len(), stock.len());
        for (index, (pass, remaining)) in passes.iter().zip(stock).enumerate() {
            let Pass::Chart {
                path,
                info,
                projection,
            } = pass
            else {
                panic!("expected a chart pass")
            };
            assert_eq!(info.id, index as u32);
            assert_eq!(info.depth, if index < 2 { -1.05 } else { -2.1 });
            assert_eq!(info.wear, (index >= 4).then_some(CompensationSide::Right));
            assert_eq!(info.finish_axial_limit_mm, Some(0.1));
            assert!(matches!(
                projection,
                Some(chipwise_camcore::pipeline::Projection::CheckOnlyAnalytic)
            ));
            assert!((path.segments[0].from().y + 1.05 + remaining).abs() < 1e-9);
        }
        let report = &pattern.report().unwrap().bands[0];
        assert_eq!(report.axial_depths_mm, [-1.05, -2.1]);
        assert_eq!(report.radial_passes_per_level, 5);
        assert_eq!(report.passes, 7);
    }

    #[test]
    fn reducing_preparation_step_preserves_explicit_finish_spacing() {
        let pattern = wall(open_boundary(), |options| {
            options.full_depth = true;
            options.spring_pass = false;
            options.radial_allowance_mm = 0.75;
        })
        .with_radial_step_limit(0.125)
        .with_finishing(Some(Finishing {
            count: 2,
            stepover: 0.25,
        }));
        let passes = plan(&pattern).unwrap();
        assert_eq!(passes.len(), 4);
        for (pass, stock) in passes.iter().zip([0.625, 0.5, 0.25, 0.0]) {
            let Pass::Chart { path, .. } = pass else {
                panic!("expected a chart pass")
            };
            assert!((path.segments[0].from().y + 1.0 + stock).abs() < 1e-9);
        }
    }

    #[test]
    fn band_limits_and_common_compensation_rules_reject_invalid_schedules() {
        for (count, stepover) in [(0, 0.1), (1, 0.36), (1, f64::NAN), (usize::MAX, 0.1)] {
            let pattern =
                wall(open_boundary(), |_| {}).with_finishing(Some(Finishing { count, stepover }));
            assert_eq!(
                plan(&pattern).unwrap_err().kind,
                PlanErrorKind::InvalidInput
            );
        }
        let alternating = wall(open_boundary(), |options| {
            options.direction = Direction::BothWays { climb_first: true };
        })
        .with_compensation(Compensation::Wear);
        assert_eq!(
            plan(&alternating).unwrap_err().kind,
            PlanErrorKind::InvalidInput
        );
        let tiny = wall(open_boundary(), |_| {}).with_radial_step_limit(f64::MIN_POSITIVE);
        assert_eq!(plan(&tiny).unwrap_err().kind, PlanErrorKind::InvalidInput);
    }

    #[test]
    fn radial_retry_only_subdivides_the_selected_run() {
        for (limits, expected) in [([0.15, 0.35], [4, 2]), ([0.35, 0.15], [2, 4])] {
            let mut pattern = wall(open_boundary(), |options| {
                options.full_depth = true;
                options.spring_pass = false;
            });
            let mut other = pattern.bands[0].clone();
            other.cut_z = -1.4;
            pattern.bands.push(other);
            let pattern = pattern.with_radial_step_limits(limits.to_vec());
            let passes = plan(&pattern).unwrap();
            assert_eq!(passes.len(), 6);
            let report = pattern.report().unwrap();
            for (band, count) in report.bands.iter().zip(expected) {
                assert_eq!(band.radial_passes_per_level, count);
            }
            let invalid = pattern.with_radial_step_limits(vec![0.1]);
            assert_eq!(
                plan(&invalid).unwrap_err().kind,
                PlanErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn grouped_wall_skin_tracks_each_prepared_band() {
        let mut pattern = wall(open_boundary(), |options| {
            options.full_depth = true;
            options.spring_pass = true;
        });
        let mut other = pattern.bands[0].clone();
        other.cut_z = -1.4;
        pattern.bands.push(other);
        let pattern = pattern.with_floor_skin_by_band(vec![0.0, 0.21]);
        let passes = plan(&pattern).unwrap();
        assert_eq!(passes.len(), 6);
        for (pass, (depth, skin)) in passes.iter().zip(
            [(-2.10, 0.), (-1.4, 0.21)]
                .into_iter()
                .flat_map(|settings| [settings; 3]),
        ) {
            assert_eq!(pass.info().depth, depth);
            assert_eq!(pass.info().finish_axial_limit_mm, Some(skin));
        }
        let invalid = pattern.with_floor_skin_by_band(vec![0.0]);
        assert_eq!(
            plan(&invalid).unwrap_err().kind,
            PlanErrorKind::InvalidInput
        );
    }

    #[test]
    fn each_band_keeps_its_own_reserve_through_start_final_and_spring() {
        let center = Point2::new(3.75, -1.25);
        let circle = |r| Boundary {
            contour: Contour2::from_bulges(
                &[[center.x + r, center.y, 1.0], [center.x - r, center.y, 1.0]],
                true,
                1e-8,
            )
            .unwrap(),
            side: Side::Inside,
        };
        let mut pattern = wall(circle(7.125), |options| {
            options.full_depth = true;
            options.start = Some(center + Point2::new(3., 4.));
            options.final_offset_mm = 0.125;
        });
        pattern.bands.push(WallBand {
            boundary: circle(4.25),
            top: -2.15,
            cut_z: -4.25,
            mesh_reserve_mm: 0.042,
        });
        let passes = plan(&pattern).unwrap();
        assert_eq!(passes.len(), 6);
        for (stage, (radius, reserve)) in [(7.125, 0.), (4.25, 0.042)].into_iter().enumerate() {
            assert_eq!(
                pattern.report().unwrap().bands[stage].mesh_reserve_mm,
                reserve
            );
            for (i, stock) in [0.3, 0., 0.].into_iter().enumerate() {
                let Pass::Chart { path, .. } = &passes[3 * stage + i] else {
                    panic!("expected a chart pass");
                };
                let mut sweep = 0.;
                for &segment in &path.segments {
                    let Seg2::Arc {
                        center: c,
                        from,
                        to,
                        ..
                    } = segment
                    else {
                        panic!("lost cylinder arc");
                    };
                    assert!(c.distance(center) < 1e-8);
                    for p in [from, to] {
                        assert!(
                            (p.distance(center) + 1. + stock + 0.125 + reserve - radius).abs()
                                < 1e-8
                        );
                    }
                    sweep += segment.sweep();
                }
                assert!((sweep.abs() - std::f64::consts::TAU).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn full_depth_requires_usable_flute_and_stops_at_resolved_tip_height() {
        for (flute, full_depth, expected) in [(3.0, true, 1), (1.0, false, 3), (1.0, true, 0)] {
            let wall = wall(open_boundary(), |options| {
                options.full_depth = full_depth;
                options.flute_length_mm = flute;
                options.radial_allowance_mm = 0.0;
                options.spring_pass = false;
            });
            let result = plan(&wall);
            if expected == 0 {
                assert!(result.unwrap_err().message.contains("usable flute length"));
            } else {
                let passes = result.unwrap();
                assert_eq!(passes.len(), expected);
                assert_eq!(passes.last().unwrap().info().depth, -2.10);
            }
        }
    }

    #[test]
    fn finishes_sharp_pocket_and_reports_each_corner() {
        let pocket = Contour2::from_bulges(
            &[
                [0.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [6.0, 6.0, 0.0],
                [0.0, 6.0, 0.0],
            ],
            true,
            0.0,
        )
        .unwrap();
        let pattern = wall(
            Boundary {
                contour: pocket,
                side: Side::Inside,
            },
            |_| {},
        );
        assert_eq!(plan(&pattern).unwrap().len(), 6);
        let leftovers = &pattern.report().unwrap().leftovers;
        assert_eq!(leftovers.len(), 4);
        for leftover in leftovers {
            let fillet = leftover.corner.unwrap();
            assert_eq!(fillet.radius_mm, 1.0);
            assert!((fillet.remaining_mm - (2.0_f64.sqrt() - 1.0)).abs() < 1e-8);
            assert!(leftover.at.truncate().abs().max_element() <= 6.0);
        }
    }

    #[test]
    fn closed_wall_starts_at_its_point_nearest_the_given_start() {
        let pocket = || Boundary {
            contour: Contour2::from_bulges(
                &[
                    [0.0, 0.0, 0.0],
                    [6.0, 0.0, 0.0],
                    [6.0, 6.0, 0.0],
                    [0.0, 6.0, 0.0],
                ],
                true,
                0.0,
            )
            .unwrap(),
            side: Side::Inside,
        };
        let starts = |start| {
            let pattern = wall(pocket(), |options| options.start = start);
            plan(&pattern)
                .unwrap()
                .iter()
                .map(|pass| {
                    let Pass::Chart { path, .. } = pass else {
                        panic!("expected a chart pass")
                    };
                    path.segments[0].from()
                })
                .collect::<Vec<_>>()
        };
        // Every radial pass starts beside the right-hand wall, level with
        // the point that was asked for.
        for start in starts(Some(Point2::new(6.0, 2.0))) {
            assert!((start.y - 2.0).abs() < 1e-6 && start.x > 3.0, "{start}");
        }
        // With no start given, the seam is half-way along a wall.
        for start in starts(None) {
            assert!(
                (start.x - 3.0).abs() < 1e-6 || (start.y - 3.0).abs() < 1e-6,
                "{start}"
            );
        }
    }

    #[test]
    fn finishes_pocket_with_undersized_rounded_corners() {
        let arc = std::f64::consts::SQRT_2 - 1.0;
        let contour = Contour2::from_bulges(
            &[
                [0.5, 0.0, 0.0],
                [5.5, 0.0, arc],
                [6.0, 0.5, 0.0],
                [6.0, 5.5, arc],
                [5.5, 6.0, 0.0],
                [0.5, 6.0, arc],
                [0.0, 5.5, 0.0],
                [0.0, 0.5, arc],
            ],
            true,
            1e-8,
        )
        .unwrap();
        let pattern = wall(
            Boundary {
                contour,
                side: Side::Inside,
            },
            |_| {},
        );
        assert_eq!(plan(&pattern).unwrap().len(), 6);
        let leftovers = &pattern.report().unwrap().leftovers;
        assert_eq!(leftovers.len(), 4);
        for leftover in leftovers {
            let corner = leftover.corner.unwrap();
            assert_eq!(corner.radius_mm, 1.0);
            assert!((corner.remaining_mm - 0.5 * arc).abs() < 1e-3);
        }
    }

    #[test]
    fn refuses_an_unreachable_band_even_if_other_bands_fit() {
        let small_round = Contour2::new(
            vec![Seg2::Arc {
                from: Point2::new(0.8, 0.0),
                to: Point2::new(0.8, 0.0),
                center: Point2::ZERO,
                ccw: true,
            }],
            true,
            0.0,
        )
        .unwrap();
        let mut pattern = wall(
            Boundary {
                contour: small_round,
                side: Side::Inside,
            },
            |_| {},
        );
        let error = plan(&pattern).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::CutterTooLarge);
        assert!(error.location.is_some());
        assert_eq!(error.finding().code.as_str(), "plan.cutter_too_large");
        pattern.bands.push(WallBand {
            mesh_reserve_mm: 0.0,
            boundary: open_boundary(),
            top: 0.0,
            cut_z: -2.10,
        });
        pattern.bands.reverse();
        let partial = plan(&pattern).unwrap_err();
        assert_eq!(partial.kind, PlanErrorKind::CutterTooLarge);
        assert_eq!(partial.location, error.location);
        assert!(pattern.report().is_none());
    }

    /// Wall bands are offset in a named plane, and the chart is read before
    /// the bands and options. A cylinder is an unsupported chart even with no
    /// band or a zero stepdown, each of which is invalid on the plane.
    #[test]
    fn wall_unsupported_chart_before_invalid_parameters() {
        use chipwise_camcore::chart::CylinderChart;
        use chipwise_geom::Unit3;

        let cylinder = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let on_cylinder = |wall: &BandedContour| {
            let error = wall
                .generate(&PatternCtx {
                    op: &OpId("test-wall".into()),
                    chart: &cylinder,
                    region: None,
                    stock: None,
                    cutter: &cutter,
                    tolerance: &ToleranceBudget::finishing(),
                    depth: -2.10,
                    cancellation: &Default::default(),
                })
                .unwrap_err();
            (error.stage, error.kind, error.location)
        };
        let on_plane = |wall: &BandedContour| {
            let error = plan(wall).unwrap_err();
            (error.stage, error.kind, error.location)
        };
        let valid = wall(open_boundary(), |_| {});
        let no_stepdown = wall(open_boundary(), |options| options.stepdown_mm = 0.0);
        let no_band = BandedContour::new(Vec::new(), valid.options);
        let invalid = (Stage::Pattern, PlanErrorKind::InvalidInput, None);
        let unsupported = (Stage::Pattern, PlanErrorKind::UnsupportedChart, None);
        for pattern in [&no_stepdown, &no_band] {
            assert_eq!(on_plane(pattern), invalid);
            assert_eq!(on_cylinder(pattern), unsupported);
        }
        assert_eq!(on_cylinder(&valid), unsupported);
    }
}

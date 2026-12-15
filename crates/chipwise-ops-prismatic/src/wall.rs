//! Finish pocket walls, island walls and shoulders on a fixed planar setup.

use std::sync::OnceLock;

use chipwise_camcore::{
    chart::StandardChart,
    link::{FinishStockLimits, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point2, Point3, RemovalCylinder, plane2d::Seg2, removal::RemovalVolumes,
    tolerance::ToleranceStage,
};

use crate::{
    contour::{Boundary, Compensation, Contour, Direction, Level, MAX_PASSES, Ordering, Side},
    floor::check_axis,
};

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
    /// Repeat the final radial contour at every axial level.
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
    /// Radial contours per level, including any spring pass.
    pub radial_passes_per_level: usize,
    /// Largest increment between adjacent levels, measured from the wall top.
    pub max_stepdown_mm: f64,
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
    /// The tool-radius fillet at a corner, or `None` for a wholly unreachable band.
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
pub struct WallFinish {
    bands: Vec<WallBand>,
    modeled_bores: Vec<RemovalCylinder>,
    floor_skins: Option<Vec<f64>>,
    options: WallOptions,
    radial_step_limit_mm: Option<f64>,
    report: OnceLock<WallReport>,
}

impl WallFinish {
    /// Construct a wall operation. The pattern validates settings during planning.
    pub const fn new(bands: Vec<WallBand>, options: WallOptions) -> Self {
        Self {
            bands,
            modeled_bores: Vec::new(),
            floor_skins: None,
            options,
            radial_step_limit_mm: None,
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

    /// Limit the spacing of radial passes without changing the stock check.
    pub const fn with_radial_step_limit(mut self, limit_mm: f64) -> Self {
        self.radial_step_limit_mm = Some(limit_mm);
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
        LinkOptions {
            leads: chipwise_camcore::link::LeadOptions {
                // A cutter-width slot has room for tangential travel along its
                // centerline, but no room to turn a lateral arc at the mouth.
                inbound: vec![arc, line],
                outbound: vec![arc, line],
                side: self.options.direction.clear_side(),
                require_lateral: true,
                cutting: true,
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
        Contour {
            boundaries: vec![guide],
            top: band.top,
            floor: band.cut_z,
            stepdown: self.options.stepdown_mm,
            radial_stock: self.options.final_offset_mm + band.mesh_reserve_mm,
            direction: self.options.direction,
            finishing: None,
            spring_pass: false,
            tabs: None,
            ordering: Ordering::ByLoop,
            compensation: Compensation::Computer,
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
            || self
                .radial_step_limit_mm
                .is_some_and(|value| !value.is_finite() || value <= 0.0)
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
        let radial_step = self
            .radial_step_limit_mm
            .unwrap_or(options.max_radial_stock_mm)
            .min(options.max_radial_stock_mm);
        // The allowance describes the incoming surface. A cut at that
        // offset would trace the rougher's last pass without taking a
        // radial increment. Divide the stock into positive cuts ending on
        // the finished wall. A zero allowance still requests one finish.
        let radial_steps = ((options.radial_allowance_mm / radial_step).ceil() as usize).max(1);
        let passes_per_level = radial_steps.saturating_add(usize::from(options.spring_pass));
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
            let stepdown = if options.full_depth && height <= options.flute_length_mm {
                height
            } else {
                options.stepdown_mm.min(options.flute_length_mm)
            };
            let count = (height / stepdown).ceil().max(1.0) as usize;
            if count.saturating_mul(passes_per_level) > MAX_PASSES - passes.len() {
                return Err(invalid(
                    "Wall finishing exceeds the pass limit. Increase stepdown or decrease radial allowance.",
                ));
            }
            let mut steps = Vec::with_capacity(count * passes_per_level);
            let mut depths = Vec::with_capacity(count);
            let mut previous = band.top;
            for index in 1..=count {
                let depth = if index == count {
                    floor
                } else {
                    band.top - height * (index as f64 / count as f64)
                };
                if depth >= previous {
                    return Err(invalid(
                        "The wall stepdown is too small for this setup depth.",
                    ));
                }
                previous = depth;
                depths.push(depth);
                steps.extend((0..radial_steps).rev().map(|remaining| Level {
                    depth,
                    finish_stock: options.radial_allowance_mm
                        * (remaining as f64 / radial_steps as f64),
                    finishing: remaining == 0,
                }));
                if options.spring_pass {
                    steps.push(Level {
                        depth,
                        finish_stock: 0.0,
                        finishing: true,
                    });
                }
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
            let prepared = match profile.prepare_levels(ctx, &steps, Projection::CheckOnlyAnalytic)
            {
                Ok(prepared) => prepared.passes,
                Err(error)
                    if matches!(
                        error.kind,
                        PlanErrorKind::RegionEmpty | PlanErrorKind::CutterTooLarge
                    ) =>
                {
                    leftovers.push(WallLeftover {
                        band: band_index,
                        at: boundary.contour.segments()[0].point_at(0.5).extend(floor),
                        corner: None,
                    });
                    reports.push(WallBandReport {
                        mesh_reserve_mm: band.mesh_reserve_mm,
                        axial_depths_mm: Vec::new(),
                        radial_passes_per_level: 0,
                        max_stepdown_mm: 0.0,
                        passes: 0,
                    });
                    continue;
                }
                Err(error) => return Err(error),
            };
            if prepared.len() > MAX_PASSES - passes.len() {
                return Err(invalid("Wall finishing exceeds the pass limit."));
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
                mesh_reserve_mm: band.mesh_reserve_mm,
                axial_depths_mm: depths,
                radial_passes_per_level: prepared.len() / count,
                max_stepdown_mm: height / count as f64,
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
        if passes.is_empty() {
            return Err(pattern_error(
                ctx,
                leftovers
                    .first()
                    .map(|leftover| (leftover.at.truncate(), leftover.at.z)),
                PlanErrorKind::CutterTooLarge,
                "No part of the selected wall is reachable with this cutter. Select a smaller cutter.",
            ));
        }
        let _ = self.report.set(WallReport {
            bands: reports,
            leftovers,
        });
        Ok(passes)
    }
}

impl Pattern for WallFinish {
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

    fn wall(boundary: Boundary, change: impl FnOnce(&mut WallOptions)) -> WallFinish {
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
        WallFinish::new(
            vec![WallBand {
                mesh_reserve_mm: 0.0,
                boundary,
                top: 0.0,
                cut_z: -2.10,
            }],
            options,
        )
    }

    fn plan(wall: &WallFinish) -> Result<Vec<Pass>, PlanError> {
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
        for (flute, expected) in [(3.0, 1), (1.0, 3)] {
            let wall = wall(open_boundary(), |options| {
                options.full_depth = true;
                options.flute_length_mm = flute;
                options.radial_allowance_mm = 0.0;
                options.spring_pass = false;
            });
            let passes = plan(&wall).unwrap();
            assert_eq!(passes.len(), expected);
            assert_eq!(passes.last().unwrap().info().depth, -2.10);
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
    fn skips_unreachable_band_and_refuses_when_none_fit() {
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
        assert_eq!(plan(&pattern).unwrap().len(), 6);
        let report = pattern.report().unwrap();
        assert_eq!(report.bands[0].passes, 0);
        assert_eq!(report.leftovers.len(), 1);
        assert_eq!(report.leftovers[0].band, 0);
        assert_eq!(report.leftovers[0].corner, None);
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
        let on_cylinder = |wall: &WallFinish| {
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
        let on_plane = |wall: &WallFinish| {
            let error = plan(wall).unwrap_err();
            (error.stage, error.kind, error.location)
        };
        let valid = wall(open_boundary(), |_| {});
        let no_stepdown = wall(open_boundary(), |options| options.stepdown_mm = 0.0);
        let no_band = WallFinish::new(Vec::new(), valid.options);
        let invalid = (Stage::Pattern, PlanErrorKind::InvalidInput, None);
        let unsupported = (Stage::Pattern, PlanErrorKind::UnsupportedChart, None);
        for pattern in [&no_stepdown, &no_band] {
            assert_eq!(on_plane(pattern), invalid);
            assert_eq!(on_cylinder(pattern), unsupported);
        }
        assert_eq!(on_cylinder(&valid), unsupported);
    }
}

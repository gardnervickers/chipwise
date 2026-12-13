//! Turn radial supports around the chart normal.
use super::{Limits, Mode, Refusal, schedule_above_floor};
use chipwise_camcore::{
    axis::{
        AxisCtx, AxisFreedom, AxisPolicy, AxisPolicyError, AxisRequest, ExplicitAxes, PassPoint,
    },
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point2, Point3, PointIn, StandardChart, Unit3, UnitIn, plane2d::Seg2, tolerance::ToleranceStage,
};
use chipwise_stockview::StockBlank;
use chipwise_toolpath::{Feed, MoveKind, PoseSample};
use std::f64::consts::{PI, TAU};

/// Fed approaches to previously visited sector boundaries.
/// Each still needs stock and assembly checks in the shared chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seam {
    /// Continue along the clockwise tangent on approach and exit.
    Tangent,
    /// Reverse the tangent lead already proposed at this boundary.
    Retrace,
    /// Approach or leave directly along the outward chart radius.
    Radial,
}

/// Use the plane normal for chart guides and keep the explicit contact
/// axes of inclined laps. Construct with the same frame as the plane chart.
/// The shared chain still resolves and verifies the actual machine motion.
#[derive(Clone, Copy, Debug)]
pub struct RevolvedAxes(Unit3);

impl RevolvedAxes {
    pub fn new(frame: chipwise_geom::Rigid<chipwise_geom::Chart, chipwise_geom::Part>) -> Self {
        Self(frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner())
    }
}

impl AxisPolicy for RevolvedAxes {
    fn explicit_axes(&self) -> ExplicitAxes {
        ExplicitAxes::Solver
    }
    fn axis(&self, _: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.0, AxisFreedom::Exact)
    }
    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        if (at.chart_normal.get() - self.0.get()).length() > 1e-10 {
            return Err(AxisPolicyError::new(
                "Revolved lap guide and plane orientations disagree.",
            ));
        }
        Ok(self.axis(at, ctx))
    }
    // This property concerns guide requests only. Explicit poses bypass them.
    fn is_constant(&self) -> bool {
        true
    }
}

/// How to traverse a complete external surface of revolution.
#[derive(Debug, Clone, Copy)]
pub enum Laps {
    /// Exact clockwise circles. Use fixed axes along the chart normal.
    UprightArcs,
    /// Clockwise pose streams with solver axes. The shared chain resolves
    /// the joint branches and the reposition between each pair of passes.
    Poses {
        /// Emit complete upright laps as chart arcs. Pair with [RevolvedAxes].
        /// Inclined sectors keep explicit poses. The post may linearize arcs.
        upright_arcs: bool,
        /// Maximum tip chord sag and orientation deviation in mm, each
        /// further restricted by its share of the planning tolerance.
        deviation: f64,
        /// Number of separately entered sectors per tilted lap.
        sectors: usize,
        /// On tilted laps only, how to re-enter a sector and leave the
        /// completed lap. First entry and intermediate exits stay tangent.
        seam: Seam,
        /// Optional angle of first tilted contact after an upright lap,
        /// in radians from chart X toward Y. Otherwise match lead bearings.
        first_tilt: Option<f64>,
    },
}

/// Rough an uninterrupted outer shoulder about chart Z with a flat mill.
/// Each (height,radius) profile vertex is measured in the planar chart,
/// starting at the floor. The radius must remain positive. The caller
/// supplies the complete profile and reserves allowance for motion error.
/// No fixture clearance, winding, engagement or cutter access is implied.
#[derive(Debug, Clone, Copy)]
pub struct RevolvedWall<'a> {
    /// Chart (Z,radius) vertices in mm.
    pub profile: &'a [(f64, f64)],
    /// Shared horizontal allowances and maximum width in mm.
    pub limits: Limits,
    /// Cross-section construction.
    pub mode: Mode,
    /// Arc or pose traversal.
    pub laps: Laps,
    /// Minimum height above the floor for the lowest point of a tilted
    /// end disc, in mm. Upper passes can move up if the stock band permits it.
    pub tilt_clearance: f64,
    /// Maximum vertical stock depth in the chart, mm.
    pub stepdown: f64,
    /// Feed on leads and cuts, mm/min.
    pub feed: f64,
    /// Extra radial clearance beyond the blank at tangent lead ends, mm.
    pub extension: f64,
}

impl Pattern for RevolvedWall<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let error =
            |kind, msg: &str| PlanError::new(ctx.op, Stage::Pattern, None, kind, msg.to_owned());
        let invalid = |msg: &str| error(PlanErrorKind::InvalidInput, msg);
        let resolution = || {
            error(
                PlanErrorKind::ToleranceNotAchievable,
                "Cannot resolve revolved wall spacing",
            )
        };
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(error(
                PlanErrorKind::UnsupportedChart,
                "Revolution requires a plane chart",
            ));
        };
        if ctx.region.is_some() {
            return Err(invalid("Revolution requires the whole circumference"));
        }
        let CutterShape::Flat { diameter } = ctx.cutter.shape() else {
            return Err(invalid("Expected flat cutter"));
        };
        let r = diameter / 2.;
        if ![self.stepdown, self.feed]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
            || !self.tilt_clearance.is_finite()
            || self.tilt_clearance < 0.
            || !self.extension.is_finite()
            || self.extension < 0.
            || self.limits.width > *diameter
        {
            return Err(invalid("Invalid revolution controls"));
        }
        super::validate(self.profile).map_err(|e| invalid(&e.to_string()))?;
        let floor = self.profile[0].0;
        let &(height, head) = self.profile.last().unwrap();
        if head <= 0. {
            return Err(invalid("Profile crosses the axis"));
        }
        let (chord, swing, sectors, first_tilt, seam, upright_arcs) = match self.laps {
            Laps::UprightArcs => (0., 0., 1, None, Seam::Tangent, true),
            Laps::Poses {
                upright_arcs,
                deviation,
                sectors,
                first_tilt,
                seam,
            } => {
                if !deviation.is_finite()
                    || deviation <= 0.
                    || sectors == 0
                    || sectors > super::MAX_CUTS
                    || first_tilt.is_some_and(|v| !v.is_finite())
                {
                    return Err(invalid("Invalid sector count, orientation or spacing"));
                }
                (
                    deviation.min(ctx.tolerance.share(ToleranceStage::Contact)),
                    deviation.min(ctx.tolerance.share(ToleranceStage::Orientation)),
                    sectors,
                    first_tilt.map(|v| v % TAU),
                    seam,
                    upright_arcs,
                )
            }
        };
        let stock = ctx.stock.ok_or_else(|| invalid("Missing incoming stock"))?;
        let empty = || {
            error(
                PlanErrorKind::NoMaterialRemaining,
                "Stock outside revolved wall band",
            )
        };
        let [_, top] = stock
            .material_extent_in(&frame, Unit3::Z)
            .map_err(|e| invalid(&e.to_string()))?
            .ok_or_else(empty)?;
        if top <= floor {
            return Err(empty());
        }
        if !top.is_finite() || top > height || top - floor > self.stepdown {
            return Err(invalid("Stock exceeds the wall or requested stepdown"));
        }
        // Enclose the blank about chart Z. An eccentric cylinder can
        // require additional air cuts. Never infer contact from this bound.
        let radial = |p| {
            frame
                .inverse()
                .apply_point(PointIn::new(p))
                .into_inner()
                .truncate()
                .length()
        };
        let outer = match stock.enclosing_blank() {
            Some(StockBlank::Cylinder { start, end, radius }) => {
                radius + radial(start).max(radial(end))
            }
            Some(StockBlank::Box(b)) => {
                let mut bound = 0_f64;
                for x in [b.min.x, b.max.x] {
                    for y in [b.min.y, b.max.y] {
                        for z in [b.min.z, b.max.z] {
                            bound = bound.max(radial(Point3::new(x, y, z)));
                        }
                    }
                }
                bound
            }
            None => return Err(invalid("Missing blank envelope")),
        };
        let limits = Limits {
            width: self.limits.width - chord - swing,
            ..self.limits
        };
        let cuts = schedule_above_floor(
            self.profile,
            outer,
            ctx.cutter,
            limits,
            self.mode,
            self.tilt_clearance,
        )
        .map_err(|cause| {
            if cause == Refusal::NoFloorStock && outer <= head + limits.leave_min {
                return empty();
            }
            super::refusal(ctx, cause)
        })?;
        let mut passes = Vec::new();
        let mut bearing = 0.;
        let mut upright = true;
        let mut remaining = 1_000_000usize;
        for cut in cuts {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let m = cut.slope;
            let norm = chipwise_trig::hypot(m, 1.);
            let x = cut.y + r / norm;
            let z = cut.z - m * r / norm;
            // Bound every horizontal slice of the tilted cylinder by
            // a circle of radius R*norm about the axis at that height.
            let nearest = x + m * (height - z);
            let clear =
                outer + self.extension + r * norm + ctx.tolerance.total() + stock.sampling_error();
            let lead = ((clear - nearest) * (clear + nearest)).sqrt();
            if !lead.is_finite() || lead <= 0. || nearest <= 0. || !z.is_finite() {
                return Err(resolution());
            }
            let offset = chipwise_trig::atan2(lead, x);
            let mut start = bearing - offset;
            if upright && m != 0. {
                start = first_tilt.unwrap_or(start)
            }
            upright = m == 0.;
            let count = if upright { 1 } else { sectors };
            if passes.len() + count > super::MAX_CUTS {
                return Err(resolution());
            }
            let sector = TAU / count as f64;
            if !upright && matches!(self.laps, Laps::UprightArcs) {
                return Err(invalid("Arc traversal requires upright contacts"));
            }
            if upright && upright_arcs {
                let (s, c) = chipwise_trig::sin_cos(start);
                let p = Point2::new(c, s) * x;
                let d = Point2::new(-s, c) * lead;
                let mut path = ChartPath::new(vec![
                    Seg2::Line { from: p + d, to: p },
                    Seg2::Arc {
                        from: p,
                        to: p,
                        center: Point2::ZERO,
                        ccw: false,
                    },
                    Seg2::Line { from: p, to: p - d },
                ]);
                path.intent = Some(
                    [MoveKind::Lead, MoveKind::Cut, MoveKind::Lead]
                        .into_iter()
                        .map(|kind| SegmentIntent {
                            kind: Some(kind),
                            feed: Some(Feed::PerMinute(self.feed)),
                        })
                        .collect(),
                );
                let mut info = PassInfo::cut(passes.len() as u32, z);
                info.prepared_entry = true;
                passes.push(Pass::Chart {
                    info,
                    path,
                    projection: Some(Projection::CheckOnlyAnalytic),
                });
            } else {
                let half = half_angle(chord, swing, x, m, (height - cut.z) * norm + r);
                let n = (sector / (2. * half)).ceil().max(1.);
                if !n.is_finite() || n > 65536. || count * (n as usize + 3) > remaining {
                    return Err(resolution());
                }
                let n = n as usize;
                remaining -= count * (n + 3);
                for slice in 0..count {
                    let mut samples = Vec::with_capacity(n + 3);
                    let sample = |angle: f64, x: f64, tangent: f64, kind| {
                        let (s, c) = chipwise_trig::sin_cos(angle);
                        let p = Point3::new(x * c - tangent * s, x * s + tangent * c, z);
                        let u = Unit3::new(Point3::new(m * c, m * s, 1.)).ok_or_else(resolution)?;
                        let tip = frame.apply_point(PointIn::new(p)).into_inner();
                        if !tip.is_finite() {
                            return Err(resolution());
                        }
                        Ok(PoseSample {
                            tip,
                            axis: frame.apply_unit(UnitIn::new(u)).into_inner(),
                            feed: Feed::PerMinute(self.feed),
                            kind,
                            contact: None,
                            tag: Default::default(),
                        })
                    };
                    let a = start - sector * slice as f64;
                    let b = start - sector * (slice + 1) as f64;
                    let approach = |angle, sign: f64, revisited: bool| {
                        let (radius, tangent) = match (upright || !revisited, seam) {
                            (true, _) | (_, Seam::Tangent) => (x, sign * lead),
                            (_, Seam::Retrace) => (x, -sign * lead),
                            (_, Seam::Radial) => (x + (clear - nearest), 0.),
                        };
                        sample(angle, radius, tangent, MoveKind::Lead)
                    };
                    samples.push(approach(a, 1., slice > 0)?);
                    samples.push(sample(a, x, 0., MoveKind::Lead)?);
                    for j in 1..=n {
                        if j % 256 == 0 {
                            ctx.cancellation.check(ctx.op, Stage::Pattern)?
                        }
                        let angle = if j == n {
                            b
                        } else {
                            a - sector * j as f64 / n as f64
                        };
                        samples.push(sample(angle, x, 0., MoveKind::Cut)?);
                    }
                    samples.push(approach(b, -1., slice + 1 == count)?);
                    let mut info = PassInfo::cut(passes.len() as u32, cut.z);
                    info.prepared_entry = true;
                    passes.push(Pass::Poses { info, samples });
                }
            }
            let exit = match (upright, seam) {
                (true, _) | (_, Seam::Tangent) => -offset,
                (_, Seam::Retrace) => offset,
                (_, Seam::Radial) => 0.,
            };
            bearing = (start - TAU + exit) % TAU;
        }
        Ok(passes)
    }
}

fn half_angle(chord: f64, swing: f64, x: f64, m: f64, reach: f64) -> f64 {
    let within =
        |share: f64, length: f64| 2. * chipwise_trig::asin((share / (2. * length)).sqrt().min(0.5));
    let mut half = within(chord, x).min(PI / 4.);
    if m != 0. {
        let lean = m.abs() / chipwise_trig::hypot(m, 1.);
        // The reach vector traces a circle around chart Z. Bound the
        // sag of that circle, including when the tip is near the axis.
        half = half.min(within(swing, reach * lean));
    }
    half
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
    use chipwise_cutter::Cutter;
    use chipwise_geom::{Rigid, tolerance::ToleranceBudget};
    use chipwise_stockview::AnalyticStock;
    use chipwise_toolpath::OpId;

    #[test]
    fn bound_tip_and_orientation_sag_separately() {
        for (x, slope, reach, chord, swing) in [
            (1., -1., 30., 1., 0.01),
            (4., -0.1, 20., 0.1, 0.001),
            (15., -0.5, 6., 0.001, 0.1),
            (1., 0., 10., 0.05, 0.),
        ] {
            let half = half_angle(chord, swing, x, slope, reach);
            let sag = 1. - chipwise_trig::cos(half);
            assert!(half > 0. && x * sag <= chord + 1e-12);
            assert!(
                reach * chipwise_trig::sin(chipwise_trig::atan(slope)).abs() * sag <= swing + 1e-12
            );
        }
    }

    fn wall() -> RevolvedWall<'static> {
        RevolvedWall {
            profile: &[(0., 8.6), (6., 7.4)],
            limits: Limits {
                leave_min: 0.225,
                leave_max: 0.31,
                width: 1.4,
            },
            mode: Mode::SingleTilt,
            tilt_clearance: 0.,
            stepdown: 6.,
            feed: 510.,
            extension: 1.,
            laps: Laps::Poses {
                upright_arcs: false,
                seam: Seam::Tangent,
                deviation: 0.01,
                sectors: 3,
                first_tilt: Some(0.37),
            },
        }
    }

    fn generate(wall: RevolvedWall<'_>, flute: f64) -> Result<Vec<Pass>, PlanError> {
        with_blank(
            wall,
            flute,
            Some(StockBlank::Cylinder {
                start: Point3::new(12., -34., 50.),
                end: Point3::new(12., -41., 50.),
                radius: 10.,
            }),
        )
    }

    fn with_blank(
        wall: RevolvedWall<'_>,
        flute: f64,
        blank: Option<StockBlank>,
    ) -> Result<Vec<Pass>, PlanError> {
        let frame = Rigid::from_axes(Point3::new(12., -35., 50.), -Unit3::Z, Unit3::X, 0.).unwrap();
        let chart = PlaneChart::new(frame);
        let stock = blank.map(|b| AnalyticStock::new(b, 0.01).unwrap());
        wall.generate(&PatternCtx {
            op: &OpId("lap".into()),
            chart: &chart,
            region: None,
            cutter: &Cutter::new(CutterShape::Flat { diameter: 6. }, flute).unwrap(),
            tolerance: &ToleranceBudget::new(0.1, [0.01; 5]).unwrap(),
            stock: stock
                .as_ref()
                .map(|s| s as &dyn chipwise_stockview::StockView),
            depth: 0.,
            cancellation: &CancellationToken::default(),
        })
    }

    #[test]
    fn upright_arc_keeps_inclined_sectors_on_a_rotated_plane() {
        let mut mixed = wall();
        let Laps::Poses { upright_arcs, .. } = &mut mixed.laps else {
            unreachable!()
        };
        *upright_arcs = true;
        let sampled = generate(wall(), 12.).unwrap();
        let passes = generate(mixed, 12.).unwrap();
        assert_eq!(sampled.len(), passes.len());
        let Pass::Chart { path, info, .. } = &passes[0] else {
            panic!()
        };
        assert!(info.prepared_entry);
        assert!(
            matches!(&path.segments[..], [Seg2::Line{..}, Seg2::Arc{from,to,ccw:false,..},Seg2::Line{..}] if from == to)
        );
        for (a, b) in passes[1..].iter().zip(&sampled[1..]) {
            let (Pass::Poses { samples: a, .. }, Pass::Poses { samples: b, .. }) = (a, b) else {
                panic!()
            };
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                assert_eq!(x.tip, y.tip);
                assert_eq!(x.axis, y.axis);
                assert_eq!(x.kind, y.kind);
            }
        }
        let frame = Rigid::from_axes(Point3::new(12., -35., 50.), -Unit3::Z, Unit3::X, 0.).unwrap();
        let policy = RevolvedAxes::new(frame);
        assert!(policy.is_constant() && policy.supports_guides());
        assert!((policy.0.get() + Unit3::Y.get()).length() < 1e-10);
        assert!(matches!(policy.explicit_axes(), ExplicitAxes::Solver));
        let mut point = PassPoint {
            guide: Point3::ZERO,
            guide_parameter: 0.,
            pass: *info,
            previous_axis: None,
            tip: None,
            chart_point: None,
            chart_normal: -Unit3::Y,
            feed_direction: Unit3::X,
            contact_normal: None,
        };
        let ctx = AxisCtx {
            cutter: &Cutter::new(CutterShape::Flat { diameter: 6. }, 12.).unwrap(),
            tolerance: &ToleranceBudget::new(0.1, [0.01; 5]).unwrap(),
            env: None,
        };
        assert!(policy.try_axis(&point, &ctx).is_ok());
        point.chart_normal = Unit3::Z;
        assert!(policy.try_axis(&point, &ctx).is_err());
    }

    #[test]
    fn rotated_sectors_share_seams_and_cover_one_lap() {
        let passes = generate(wall(), 12.).unwrap();
        assert_eq!(passes.len(), 4);
        let local = |p: Point3| Point3::new(50. - p.z, p.x - 12., -35. - p.y);
        let mut sweep = 0.;
        for (i, pass) in passes[1..].iter().enumerate() {
            let Pass::Poses { samples, info } = pass else {
                panic!()
            };
            assert!(info.prepared_entry);
            let body = &samples[1..samples.len() - 1];
            for s in [&samples[0], samples.last().unwrap()] {
                let p = local(s.tip);
                let u = s.axis.get();
                let axis = Point3::new(-u.z, u.x, -u.y);
                let high = p + axis * ((6. - p.z) / axis.z);
                assert!(high.truncate().length() - 3. / axis.z >= 11.);
            }
            let Pass::Poses { samples: next, .. } = &passes[1 + (i + 1) % 3] else {
                panic!()
            };
            assert!(body.last().unwrap().tip.distance(next[1].tip) < 1e-10);
            let angle = |s: &PoseSample| {
                let p = local(s.tip);
                chipwise_trig::atan2(p.y, p.x)
            };
            assert!(chipwise_trig::cos(angle(&body[0]) - 0.37 + TAU * i as f64 / 3.) > 1. - 1e-10);
            for w in body.windows(2) {
                let d = (angle(&w[0]) - angle(&w[1])).rem_euclid(TAU);
                assert!(d > 0. && d < 0.1);
                sweep += d;
                let p = local(w[1].tip);
                let u = w[1].axis.get();
                let axis = Point3::new(-u.z, u.x, -u.y);
                let high = p + axis * ((6. - p.z) / axis.z);
                let leave = high.truncate().length() - 3. / axis.z - 7.4;
                assert!((0.225 - 1e-10..=0.31 + 1e-10).contains(&leave));
            }
        }
        assert!((sweep - TAU).abs() < 1e-10);
    }

    #[test]
    fn seam_variants_change_only_the_revisited_leads_on_one_tilt() {
        fn paths(seam: Seam, sectors: usize) -> Vec<Vec<PoseSample>> {
            let mut pattern = wall();
            pattern.laps = Laps::Poses {
                upright_arcs: false,
                seam,
                sectors,
                deviation: 0.01,
                first_tilt: None,
            };
            generate(pattern, 12.)
                .unwrap()
                .into_iter()
                .map(|pass| {
                    let Pass::Poses { samples, .. } = pass else {
                        panic!()
                    };
                    samples
                })
                .collect()
        }
        for sectors in [1, 2, 5] {
            let tangent = paths(Seam::Tangent, sectors);
            for seam in [Seam::Retrace, Seam::Radial] {
                let paths = paths(seam, sectors);
                assert_eq!(paths.len(), sectors + 1);
                for (i, path) in paths.iter().enumerate() {
                    assert_eq!(path.len(), tangent[i].len());
                    for (j, s) in path.iter().enumerate() {
                        let original = &tangent[i][j];
                        assert_eq!(s.axis, original.axis);
                        assert_eq!(s.kind, original.kind);
                        assert_eq!(s.feed, original.feed);
                        let entry = j == 0 && i > 1;
                        let exit = j + 1 == path.len() && i == sectors;
                        if !entry && !exit {
                            assert_eq!(s.tip, original.tip);
                            continue;
                        }
                        let contact = path[if entry { 1 } else { j - 1 }].tip;
                        match seam {
                            Seam::Retrace => {
                                let prior = if entry {
                                    paths[i - 1].last().unwrap()
                                } else {
                                    &paths[1][0]
                                };
                                assert!(s.tip.distance(prior.tip) < 1e-10);
                            }
                            Seam::Radial => {
                                let radial =
                                    Point3::new(contact.x - 12., 0., contact.z - 50.).normalize();
                                let travel = s.tip - contact;
                                assert!(
                                    travel.dot(radial) > 0.
                                        && travel.cross(radial).length() < 1e-10
                                );
                                assert!(travel.length() < contact.distance(original.tip));
                                let u = s.axis.get();
                                let top = s.tip + u * ((-41. - s.tip.y) / u.y);
                                assert!(
                                    chipwise_trig::hypot(top.x - 12., top.z - 50.) - 3. / u.y.abs()
                                        >= 11.
                                );
                            }
                            _ => unreachable!(),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tilt_clearance_keeps_the_floor_and_rechecks_the_residual_band() {
        let mut pattern = wall();
        pattern.limits.width = 0.5;
        pattern.tilt_clearance = 0.2;
        let paths = generate(pattern, 12.).unwrap();
        let mut raised = 0;
        for pass in paths {
            let Pass::Poses { samples, .. } = pass else {
                panic!()
            };
            let s = &samples[1];
            let u = s.axis.get();
            let lean = chipwise_trig::hypot(u.x, u.z);
            let low = -35. - s.tip.y - 3. * lean;
            if lean == 0. {
                assert!(low.abs() < 1e-10);
            } else {
                assert!(low >= 0.2 - 1e-10);
                raised += 1;
            }
        }
        assert!(raised > 3);
        // Raising the single inclination by 0.5 adds 0.1 mm at the
        // top, exceeding the available 0.085 mm residual budget.
        for tilt_clearance in [0.5, 6., -0.1, f64::NAN] {
            assert!(
                generate(
                    RevolvedWall {
                        tilt_clearance,
                        ..pattern
                    },
                    12.
                )
                .is_err()
            );
        }
        assert!(
            generate(
                RevolvedWall {
                    mode: Mode::Supports,
                    tilt_clearance: 0.5,
                    ..pattern
                },
                12.
            )
            .is_err()
        );
    }

    #[test]
    fn blank_corners_and_eccentricity_bound_the_approach() {
        assert!(with_blank(wall(), 12., None).is_err());
        let square = StockBlank::Box(chipwise_geom::Aabb3 {
            min: Point3::new(4., -41., 42.),
            max: Point3::new(20., -34., 58.),
        });
        let offset = StockBlank::Cylinder {
            start: Point3::new(14., -34., 50.),
            end: Point3::new(14., -41., 50.),
            radius: 10.,
        };
        for (blank, outer) in [(square, chipwise_trig::hypot(8_f64, 8.)), (offset, 12.)] {
            let passes = with_blank(wall(), 12., Some(blank)).unwrap();
            let Pass::Poses { samples, .. } = &passes[0] else {
                panic!()
            };
            let p = samples[0].tip;
            assert!(chipwise_trig::hypot(p.x - 12., p.z - 50.) >= outer + 1. + 3.);
        }
    }

    #[test]
    fn refuse_invalid_laps_and_short_reach() {
        for laps in [
            Laps::UprightArcs,
            Laps::Poses {
                upright_arcs: false,
                seam: Seam::Tangent,
                deviation: 0.01,
                sectors: 0,
                first_tilt: None,
            },
            Laps::Poses {
                upright_arcs: false,
                seam: Seam::Tangent,
                deviation: 0.,
                sectors: 1,
                first_tilt: None,
            },
            Laps::Poses {
                upright_arcs: false,
                seam: Seam::Tangent,
                deviation: 0.01,
                sectors: 1,
                first_tilt: Some(f64::NAN),
            },
        ] {
            assert!(generate(RevolvedWall { laps, ..wall() }, 12.).is_err());
        }
        assert!(
            generate(
                RevolvedWall {
                    stepdown: 5.9,
                    ..wall()
                },
                12.
            )
            .is_err()
        );
        assert!(
            generate(
                RevolvedWall {
                    profile: &[(0., 8.6), (5.99, 7.4)],
                    ..wall()
                },
                12.
            )
            .is_err()
        );
        assert_eq!(
            generate(wall(), 5.99).unwrap_err().kind,
            PlanErrorKind::InsufficientFluteLength
        );
        let passes = generate(
            RevolvedWall {
                laps: Laps::UprightArcs,
                mode: Mode::Levels,
                ..wall()
            },
            12.,
        )
        .unwrap();
        assert!(passes.len() > 4 && passes.iter().all(|p| matches!(p, Pass::Chart { .. })));
    }
}

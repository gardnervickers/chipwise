//! A constant-lead slot with separately picked, flat, round end floors.
use super::*;
use crate::wrapped::{WrapError, WrapFrame, WrappedFloor};
use chipwise_camcore::chart::ChartGeometry;

/// The two ends of a cutter-width slot, matched to the picked groove.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SlotEnds {
    /// End centres in continuous chart millimetres.
    pub centres: [Point2; 2],
    /// Radius of each matching half-disc in millimetres.
    pub cutter: f64,
    /// Signed level of the flat end floors from the reference cylinder.
    pub level: f64,
    /// Tangential reach of each half-disc towards the groove.
    pub overhang: f64,
}

impl WrapFrame {
    /// The groove's cylinder and the two half-discs that close it. The
    /// diameter of a half-disc must match the groove end after translation
    /// along the cutter axis. The floor in between may be deeper.
    pub fn rounded_slot(
        &self,
        loops: &[Vec<Point3>],
        tol: f64,
    ) -> Result<(WrappedFloor, SlotEnds), WrapError> {
        let invalid = || {
            WrapError::Region(
                "Pick one constant-lead groove floor and its two matching semicircular end floors."
                    .into(),
            )
        };
        let mut floors = loops.iter().enumerate().filter_map(|(i, path)| {
            self.floor_loops(std::slice::from_ref(path), tol)
                .ok()
                .map(|floor| (i, floor))
        });
        let (main, floor) = floors.next().ok_or_else(invalid)?;
        if loops.len() != 3 || floors.next().is_some() || floor.around {
            return Err(invalid());
        }
        let [component] = floor.region.components() else {
            return Err(invalid());
        };
        if !component.holes.is_empty() {
            return Err(invalid());
        }
        let mut ends = Vec::new();
        for (_, points) in loops.iter().enumerate().filter(|(i, _)| *i != main) {
            // A straight diameter and one circular arc. Require a sampled
            // half-circle on just one side, on a radial tool's end plane.
            let edge = points
                .windows(2)
                .max_by(|a, b| a[0].distance(a[1]).total_cmp(&b[0].distance(b[1])))
                .ok_or_else(invalid)?;
            let centre = edge[0].midpoint(edge[1]);
            let cutter = centre.distance(edge[0]);
            let (x, r) = self.cylindrical(centre);
            let axis = Unit3::new(centre - self.origin() - self.axis().get() * x)
                .ok_or_else(invalid)?
                .get();
            let side = axis.cross(edge[0] - centre) / cutter;
            let tangent = self.axis().get().cross(axis);
            let mut extent = 0.0;
            for &p in points {
                if (p - centre).dot(axis).abs() > tol || (p.distance(centre) - cutter).abs() > tol {
                    return Err(invalid());
                }
                let d = (p - centre).dot(side);
                if d * extent < -tol * cutter {
                    return Err(invalid());
                }
                if d.abs() > extent.abs() {
                    extent = d;
                }
            }
            if extent.abs() < 0.9 * cutter || cutter <= tol {
                return Err(invalid());
            }
            // Match in the unwrapped chart so two ends on the same meridian
            // remain a full turn apart. A step up to each end is allowed.
            let project = |p: Point3| -> Result<Point2, WrapError> {
                let along = (p - centre).dot(tangent);
                let floor_radius = self.radius() + floor.level;
                let radial = (floor_radius * floor_radius - along * along).sqrt();
                Ok(self.chart().to_chart(p + axis * (radial - r))?)
            };
            let pair = [project(edge[0])?, project(edge[1])?];
            let mut matching = component.outer.segments().iter().filter_map(|segment| {
                let near = |p: Point2, q: Point2| self.chart().unwrap_near(p, q).distance(q) <= tol;
                let (a, b) = (segment.from(), segment.to());
                ((near(pair[0], a) && near(pair[1], b)) || (near(pair[0], b) && near(pair[1], a)))
                    .then(|| a.midpoint(b))
            });
            let q = matching.next().ok_or_else(invalid)?;
            if matching.next().is_some() {
                return Err(invalid());
            }
            let reach = (edge[0] - centre).dot(tangent).abs();
            ends.push((q, cutter, r, reach, side.dot(tangent) * extent));
        }
        ends.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let (a, b) = (ends[0], ends[1]);
        if (a.1 - b.1).abs() > tol
            || (a.2 - b.2).abs() > tol
            || a.4 >= 0.
            || b.4 <= 0.
            || a.2 < self.radius() + floor.level - tol
            || a.0.distance(b.0) < 2. * a.1
        {
            return Err(invalid());
        }
        Ok((
            floor,
            SlotEnds {
                centres: [a.0, b.0],
                cutter: a.1.min(b.1),
                level: a.2.max(b.2) - self.radius(),
                overhang: a.3.max(b.3),
            },
        ))
    }
}

impl SlotEnds {
    pub(super) fn fingerprint(self, h: &mut FingerprintHasher) {
        h.write_str("rounded-slot");
        h.write_value(&self.centres);
        h.write_f64(self.cutter);
        h.write_f64(self.level);
        h.write_f64(self.overhang);
    }

    /// The leading corner of the cutter must clear the plane while its axis
    /// turns off the end. Project the half-disc onto that axis.
    pub(super) fn support(self, q: Point2, reference: f64) -> f64 {
        let angle = (q.y - self.centres[0].y)
            .abs()
            .min((q.y - self.centres[1].y).abs())
            / reference;
        if angle > std::f64::consts::FRAC_PI_2 {
            return f64::NEG_INFINITY;
        }
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        (reference + self.level) * cos + self.overhang * sin - reference
    }
}

impl WrappedPocket {
    pub(super) fn slot(
        &self,
        ctx: &PatternCtx<'_>,
        ends: SlotEnds,
        reference: f64,
        cutter: f64,
        mut levels: Vec<Level>,
        tolerance: f64,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, None, PlanErrorKind::InvalidInput, message);
        if ends.level >= self.start_level {
            return Err(invalid(
                "The selected end floors must be below the start level.",
            ));
        }
        self.require_full_width_cut(ctx)?;
        if self.region.components().iter().any(|c| !c.holes.is_empty()) {
            return Err(invalid(
                "The full-width cut between rounded ends crosses a protected or unresolved inner trim. Select the cylindrical floor alone with a smaller tool.",
            ));
        }
        // Fit the complete centreline against the two side walls on the
        // floor. The same scaled footprint that trims ordinary rows defines
        // the part that can descend below the flat ends.
        let radius = reference + self.final_level;
        let scale = cutter / (reference * chipwise_trig::atan(cutter / radius));
        let [a, b] = ends.centres.map(|p| Point2::new(p.x, p.y * scale));
        let direction = (b - a).normalize();
        let region = self.scaled(
            ctx,
            scale,
            0.25 * tolerance,
            std::f64::consts::TAU * reference,
        )?;
        let no_fit = || {
            invalid(
                "The selected floors do not form a straight cutter-width slot in the unwrapped chart.",
            )
        };
        let [component] = region.components() else {
            return Err(no_fit());
        };
        for edge in component.outer.segments() {
            let distance = |p: Point2| direction.perp_dot(p - a);
            let (from, to) = (distance(edge.from()), distance(edge.to()));
            if (from.abs() - cutter).abs() > SLOT_FIT_MM
                || (from * to < 0.0
                    && [a, b]
                        .iter()
                        .all(|&end| edge.from().midpoint(edge.to()).distance(end) > SLOT_FIT_MM))
            {
                return Err(no_fit());
            }
        }
        if cutter <= SLOT_FIT_MM {
            return Err(no_fit());
        }
        let eroded = region
            .offset(-(cutter - SLOT_FIT_MM), OffsetOptions::default())
            .map_err(|_| no_fit())?
            .region;
        let cuts = eroded
            .segment_intervals(Seg2::Line { from: a, to: b })
            .map_err(|_| no_fit())?;
        let [inner] = cuts.as_slice() else {
            return Err(no_fit());
        };
        let clipped = [inner.start, inner.end].map(|t| ends.centres[0].lerp(ends.centres[1], t));
        // End on each plane before the shorter passes on the deeper floor.
        let i = levels.partition_point(|level| level.depth > ends.level);
        if levels
            .get(i)
            .is_some_and(|level| level.depth < ends.level - 1e-8)
        {
            levels.insert(
                i,
                Level {
                    depth: ends.level,
                    radius: reference + ends.level,
                },
            );
        }
        let lift = 0.5 * tolerance;
        let mut samples = vec![];
        let mut depth = self.start_level + ENTRY_CLEARANCE_MM;
        let mut previous = ends.centres[0];
        for level in &levels {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let [mut from, mut to] = if level.depth < ends.level - 1e-8 {
                clipped
            } else {
                ends.centres
            };
            if previous.distance(to) < previous.distance(from) {
                std::mem::swap(&mut from, &mut to);
            }
            if previous != from {
                self.run(
                    ctx,
                    (previous, depth),
                    (from, depth),
                    reference,
                    MoveKind::Cut,
                    lift,
                    &mut samples,
                )?;
            }
            let length =
                chipwise_trig::hypot(to.x - from.x, (to.y - from.y) * level.radius / reference);
            let travel = (depth - level.depth) / (length * chipwise_trig::tan(self.ramp_angle));
            let legs = travel.ceil().max(1.0);
            if !legs.is_finite() || legs > MAX_RAMP_LEGS {
                return Err(invalid("The slot is too short for the selected ramp."));
            }
            // If the descent fits in less than half the row, ramp only
            // that far, finish back to the start, then traverse the groove
            // once. A longer ramp costs less travel as a complete row.
            let mut start = from;
            let mut end = to;
            if travel < 0.5 {
                let bottom = from.lerp(to, travel);
                self.run(
                    ctx,
                    (from, depth),
                    (bottom, level.depth),
                    reference,
                    MoveKind::Ramp,
                    lift,
                    &mut samples,
                )?;
                self.run(
                    ctx,
                    (bottom, level.depth),
                    (from, level.depth),
                    reference,
                    MoveKind::Cut,
                    lift,
                    &mut samples,
                )?;
            } else {
                let z = |i: usize| depth + (level.depth - depth) * i as f64 / legs;
                for i in 0..legs as usize {
                    self.run(
                        ctx,
                        (start, z(i)),
                        (end, z(i + 1)),
                        reference,
                        MoveKind::Ramp,
                        lift,
                        &mut samples,
                    )?;
                    std::mem::swap(&mut start, &mut end);
                }
            }
            self.run(
                ctx,
                (start, level.depth),
                (end, level.depth),
                reference,
                MoveKind::Cut,
                lift,
                &mut samples,
            )?;
            previous = end;
            depth = level.depth;
        }
        let mut passes = Vec::new();
        self.finish_rows(ctx, levels.last().unwrap(), &mut samples, &mut passes)?;
        Ok(passes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_camcore::pattern::Pattern;
    use chipwise_cutter::Cutter;
    use chipwise_geom::{Vec3, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;
    use std::f64::consts::{PI, TAU};

    // A rectangle swept normal to a one-turn helix of radius 16 and
    // 30 mm lead. Each end is a half-disc one mm higher than the groove.
    fn slot_loops() -> [Vec<Point3>; 3] {
        let width = Vec3::new(16., 0., -30. / TAU).normalize() * 4.;
        let side = |i: usize, sign: f64| {
            let u = i as f64 / 24.;
            let (sin, cos) = chipwise_trig::sin_cos(TAU * u);
            Point3::new(
                30. * u + sign * width.x,
                13. * cos - sign * width.z * sin,
                13. * sin + sign * width.z * cos,
            )
        };
        let mut groove: Vec<_> = (0..=24)
            .map(|i| side(i, 1.))
            .chain((0..=24).rev().map(|i| side(i, -1.)))
            .collect();
        groove.push(groove[0]);
        let end = |x, sign| {
            let mut points: Vec<_> = (0..=8)
                .map(|i| {
                    let (sin, cos) = chipwise_trig::sin_cos(PI * f64::from(i) / 8.);
                    Point3::new(x, 14., 0.) + width * cos + width.cross(Vec3::Y) * (sin * sign)
                })
                .collect();
            points.push(points[0]);
            points
        };
        [end(30., 1.), groove, end(0., -1.)]
    }

    #[test]
    fn wrapped_slot_reaches_both_end_planes_and_keeps_deeper_cuts_between_them() {
        let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 19., Unit3::Y).unwrap();
        let mut loops = slot_loops();
        let (floor, ends) = frame.rounded_slot(&loops, 0.01).unwrap();
        let mut pocket = WrappedPocket {
            region: floor.region,
            start_level: 0.,
            final_level: floor.level,
            stepdown: 2.,
            stepover: 2.,
            wall_allowance: 0.,
            ramp_angle: 5.0f64.to_radians(),
            wall_pass: true,
            cut_feed_mm_min: 240.,
            around: false,
            slot_ends: Some(ends),
        };
        let run = |pocket: &WrappedPocket, diameter| {
            pocket.generate(&PatternCtx {
                op: &OpId("groove".into()),
                chart: frame.chart(),
                region: None,
                cutter: &Cutter::new(CutterShape::Flat { diameter }, 10.).unwrap(),
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: floor.level,
                cancellation: &Default::default(),
            })
        };
        pocket.wall_allowance = 0.2;
        assert!(
            run(&pocket, 8.)
                .unwrap_err()
                .to_string()
                .contains("each wall")
        );
        pocket.wall_allowance = 0.;
        let passes = run(&pocket, 8.).unwrap();
        let [Pass::Poses { samples, info }] = passes.as_slice() else {
            panic!("one continuous slot")
        };
        assert!(info.prepared_entry);
        assert_eq!(samples[1].kind, MoveKind::Ramp);
        for x in [0., 30.] {
            let centre = Point3::new(x, 14., 0.);
            assert!(
                samples
                    .iter()
                    .any(|p| p.tip.distance(centre) < 0.002 && p.axis.angle_to(&Unit3::Y) < 1e-6)
            );
        }
        let mut deep = false;
        for p in samples {
            let (x, r) = frame.cylindrical(p.tip);
            if r < 13.1 {
                deep = true;
                assert!(x > 1. && x < 29.);
            }
        }
        assert!(deep);
        for diameter in [6., 9.] {
            assert!(
                run(&pocket, diameter)
                    .unwrap_err()
                    .to_string()
                    .contains("Ø8.000 mm flat end mill")
            );
        }
        // A small exclusion near the pad would escape a check of only the
        // shorter, deeper rows. The full-width pass still crosses it.
        let island = Region2::circle(ends.centres[0].lerp(ends.centres[1], 0.02), 0.2).unwrap();
        pocket.region = pocket
            .region
            .boolean(&island, BooleanOp::Difference, OffsetOptions::default())
            .unwrap()
            .region;
        assert!(
            run(&pocket, 8.)
                .unwrap_err()
                .to_string()
                .contains("inner trim")
        );
        for p in &mut loops[0] {
            p.x += 1.;
        }
        assert!(frame.rounded_slot(&loops, 0.01).is_err());
    }
}

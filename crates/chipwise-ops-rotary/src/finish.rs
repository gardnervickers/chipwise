//! Finishing passes around a rotary axis: rings, one continuous helix, or
//! lines along the axis.
//!
//! The pattern only lays out guides on a cylinder chart. The pipeline's
//! axis policy chooses the tool direction at each guide point, and the
//! contact engine drops the real cutter along the chart normal, so the
//! result is gouge-free on shapes that are not round, such as a cam lobe.

use chipwise_camcore::{
    chart::OffsetModel,
    link::{LinkOptions, OrderingMode},
    pattern::{
        ChartPath, DirectionHint, LineDirection, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent,
    },
    pipeline::{FingerprintHasher, PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point2, Polyline2, plane2d::Seg2};
use chipwise_toolpath::MoveKind;

const MAX_PASSES: f64 = 100_000.0;

/// How finishing guides are laid on the cylinder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishStyle {
    /// Closed rings around the axis, stepping along it.
    Rings,
    /// One continuous pass: a ring, a helix to the far end, and a ring.
    /// The rotary turns one way throughout.
    Helix,
    /// Lines along the axis, stepping around it.
    Axial,
}

/// Distance between neighbouring passes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stepover {
    /// Largest cusp left between passes of a ball or corner radius, in
    /// millimetres, on a round surface at the envelope radius.
    Cusp(f64),
    /// Distance between passes on the envelope surface, in millimetres.
    Distance(f64),
}

/// Finish the surface inside an axial range, all the way around the axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryFinish {
    /// Layout of the guides.
    pub style: FinishStyle,
    /// First and last chart position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Chart arc position where rings and the helix start, in millimetres.
    pub start_arc: f64,
    /// Chart level of the guides, at or below the lowest surface to finish.
    pub level: f64,
    /// Radius of the smallest coaxial cylinder containing the surface, in
    /// millimetres. Passes are spaced for this radius, where they are
    /// farthest apart.
    pub envelope_radius: f64,
    /// Spacing between passes.
    pub stepover: Stepover,
    /// Whether rings and axial lines alternate direction. Alternating keeps
    /// the rotary from winding up over many rings.
    pub direction: LineDirection,
}

/// Cut in the generated order, which is already the shortest way through.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        ordering: OrderingMode::AsGiven,
        ..LinkOptions::default()
    }
}

impl RotaryFinish {
    fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
    }

    /// Pass spacing along the axis and around it, both measured on the
    /// envelope surface in millimetres.
    fn steps(&self, ctx: &PatternCtx<'_>) -> Result<(f64, f64), PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        match self.stepover {
            Stepover::Distance(step) if step.is_finite() && step > 0.0 => Ok((step, step)),
            Stepover::Distance(_) => Err(invalid("Stepover must be finite and positive.")),
            Stepover::Cusp(cusp) => {
                let nose = match *ctx.cutter.shape() {
                    CutterShape::Ball { diameter } => 0.5 * diameter,
                    CutterShape::Bull { corner_radius, .. } if corner_radius > 0.0 => corner_radius,
                    _ => {
                        return Err(invalid(
                            "A cusp height needs a ball or corner-radius cutter. Give a stepover distance instead.",
                        ));
                    }
                };
                if !(cusp.is_finite() && cusp > 0.0 && cusp < nose) {
                    return Err(invalid(
                        "Cusp height must be positive and smaller than the cutter's nose radius.",
                    ));
                }
                // Along the axis the surface is straight: two noses a step
                // apart leave a cusp of height h when the step is the chord
                // 2 sqrt(h (2 rho - h)).
                let along = 2.0 * (cusp * (2.0 * nose - cusp)).sqrt();
                // Around the axis the surface curves away from the nose, so
                // the same cusp needs a shorter step. For a convex radius R
                // the small-cusp chord is sqrt(8 h rho R / (R + rho)).
                let radius = self.envelope_radius;
                let around = (8.0 * cusp * nose * radius / (radius + nose)).sqrt();
                Ok((along, around.min(along)))
            }
        }
    }
}

impl Pattern for RotaryFinish {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary finishing needs a cylinder chart."));
        };
        let [first, last] = self.axial;
        if !(first.is_finite() && last.is_finite() && first < last) {
            return Err(invalid("Give the axial range as two increasing positions."));
        }
        if !(self.start_arc.is_finite() && self.level.is_finite()) {
            return Err(invalid("The start arc and guide level must be finite."));
        }
        if !(self.envelope_radius.is_finite() && self.envelope_radius > 0.0) {
            return Err(invalid("The envelope radius must be finite and positive."));
        }
        if reference + self.level <= 0.0 {
            return Err(invalid("The guide level is at or below the rotary axis."));
        }
        let (along, around) = self.steps(ctx)?;
        let period = std::f64::consts::TAU * reference;
        let length = last - first;
        let rows = (length / along).ceil().max(1.0);
        // Chart arc is measured at the reference radius.
        let columns = (std::f64::consts::TAU * self.envelope_radius / around)
            .ceil()
            .max(3.0);
        if rows > MAX_PASSES || columns > MAX_PASSES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the surface.",
            ));
        }
        let (rows, columns) = (rows as u32, columns as u32);
        let start = self.start_arc;
        let reverse = |index: u32| self.direction == LineDirection::Zigzag && index % 2 == 1;
        let mut passes = Vec::new();
        let mut push = |points: Vec<Point2>, reversed: bool| -> Result<(), PlanError> {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let mut info = PassInfo::cut(passes.len() as u32, self.level);
            if reversed {
                info.direction = DirectionHint::Reverse;
            }
            let path = Polyline2::new(points).map_err(|error| {
                Self::error(ctx, PlanErrorKind::InvalidInput, error.to_string())
            })?;
            passes.push(Pass::Chart {
                info,
                path: path.into(),
                projection: Some(Projection::ChartNormal),
            });
            Ok(())
        };
        match self.style {
            FinishStyle::Rings => {
                for row in 0..=rows {
                    let u = first + length * f64::from(row) / f64::from(rows);
                    let mut ring = vec![Point2::new(u, start), Point2::new(u, start + period)];
                    if reverse(row) {
                        ring.reverse();
                    }
                    push(ring, reverse(row))?;
                }
            }
            FinishStyle::Helix => {
                // A full ring at each end finishes the ends the helix leaves.
                let turns = f64::from(rows);
                push(
                    vec![
                        Point2::new(first, start),
                        Point2::new(first, start + period),
                        Point2::new(last, start + period * (1.0 + turns)),
                        Point2::new(last, start + period * (2.0 + turns)),
                    ],
                    false,
                )?;
            }
            FinishStyle::Axial => {
                for column in 0..columns {
                    let v = start + period * f64::from(column) / f64::from(columns);
                    let mut line = vec![Point2::new(first, v), Point2::new(last, v)];
                    if reverse(column) {
                        line.reverse();
                    }
                    push(line, reverse(column))?;
                }
            }
        }
        Ok(passes)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-finish");
        h.write_str(match self.style {
            FinishStyle::Rings => "rings",
            FinishStyle::Helix => "helix",
            FinishStyle::Axial => "axial",
        });
        let (kind, step) = match self.stepover {
            Stepover::Cusp(cusp) => ("cusp", cusp),
            Stepover::Distance(step) => ("distance", step),
        };
        h.write_str(kind);
        for value in [
            self.axial[0],
            self.axial[1],
            self.start_arc,
            self.level,
            self.envelope_radius,
            step,
        ] {
            h.write_f64(value);
        }
        h.write_str(match self.direction {
            LineDirection::OneWay => "one-way",
            LineDirection::Zigzag => "zigzag",
        });
    }
}

/// Rough the bar down toward the part in levels around the rotary axis.
///
/// Each level is a helical ramp down one turn from just above the previous
/// level, then rings along the axis that alternate direction, each joined
/// to the next by a step along the axis. The contact
/// engine searches down to the level and stops on the part first wherever
/// the part stands higher, so each level removes at most one stepdown of
/// stock and follows the part where it reaches the level. All levels make
/// one continuous pass, returning along the axis just above each level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryRough {
    /// The layout of each level: its axial range, start arc, envelope and
    /// stepover. Its `level` is the deepest level and its style is unused.
    pub finish: RotaryFinish,
    /// Chart level of the material surface, above the first level.
    pub top_level: f64,
    /// Largest level change between levels, in millimetres.
    pub stepdown: f64,
}

const MAX_LEVELS: f64 = 10_000.0;
/// Height above the previous level at which a level's ramp starts, in mm.
const RAMP_START_MM: f64 = 0.5;

impl Pattern for RotaryRough {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid =
            |message: &str| RotaryFinish::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary roughing needs a cylinder chart."));
        };
        let layout = &self.finish;
        let bottom = layout.level;
        let [first, last] = layout.axial;
        if !(first.is_finite() && last.is_finite() && first <= last) {
            return Err(invalid("Give the axial range as two increasing positions."));
        }
        if !(self.top_level.is_finite() && self.top_level > bottom) {
            return Err(invalid(
                "The material surface must be above the deepest level.",
            ));
        }
        if !(self.stepdown.is_finite() && self.stepdown > 0.0) {
            return Err(invalid("Stepdown must be finite and positive."));
        }
        if reference + bottom <= 0.0 {
            return Err(invalid("The deepest level is at or below the rotary axis."));
        }
        let (along, _) = layout.steps(ctx)?;
        let count = ((self.top_level - bottom) / self.stepdown).ceil().max(1.0);
        let rows = ((last - first) / along).ceil().max(0.0);
        if count > MAX_LEVELS || rows > MAX_PASSES {
            return Err(invalid(
                "The stepdown or stepover is too fine for the stock.",
            ));
        }
        let (count, rows) = (count as u32, rows as u32);
        let period = std::f64::consts::TAU * reference;
        let mut points = vec![Point2::new(first, layout.start_arc)];
        let mut depths = vec![self.top_level + RAMP_START_MM];
        let mut kinds = Vec::new();
        let mut push = |point: Point2, depth: f64, kind: MoveKind| {
            points.push(point);
            depths.push(depth);
            kinds.push(kind);
        };
        let mut arc = layout.start_arc;
        let mut above = self.top_level;
        for index in 1..=count {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let level = if index == count {
                bottom
            } else {
                self.top_level - (self.top_level - bottom) * f64::from(index) / f64::from(count)
            };
            if index > 1 {
                // Back along the axis just above the level just cut, which
                // that level's rings cleared from end to end.
                // A single ring rises over a quarter turn instead.
                let lift = above + RAMP_START_MM;
                if rows == 0 {
                    arc += 0.25 * period;
                }
                push(Point2::new(first, arc), lift, MoveKind::Cut);
            }
            // Down one turn in two halves, arriving where the first ring starts.
            let from = above + RAMP_START_MM;
            push(
                Point2::new(first, arc + 0.5 * period),
                0.5 * (from + level),
                MoveKind::Ramp,
            );
            arc += period;
            push(Point2::new(first, arc), level, MoveKind::Ramp);
            // Rings stepping along the axis, alternating direction, each in two halves.
            for row in 0..=rows {
                let u = if rows == 0 {
                    first
                } else {
                    first + (last - first) * f64::from(row) / f64::from(rows)
                };
                if row > 0 {
                    push(Point2::new(u, arc), level, MoveKind::Cut);
                }
                let turn = if row % 2 == 0 { period } else { -period };
                push(Point2::new(u, arc + 0.5 * turn), level, MoveKind::Cut);
                arc += turn;
                push(Point2::new(u, arc), level, MoveKind::Cut);
            }
            above = level;
        }
        // All levels make one pass: the linker certifies a new piece against
        // stock that may not yet include the pieces just before it.
        let segments = points
            .windows(2)
            .map(|pair| Seg2::Line {
                from: pair[0],
                to: pair[1],
            })
            .collect();
        let mut info = PassInfo::cut(0, bottom);
        info.prepared_entry = true;
        Ok(vec![Pass::Chart {
            info,
            path: ChartPath {
                segments,
                depths: Some(depths),
                intent: Some(
                    kinds
                        .into_iter()
                        .map(|kind| SegmentIntent {
                            kind: Some(kind),
                            feed: None,
                        })
                        .collect(),
                ),
            },
            projection: Some(Projection::ChartNormal),
        }])
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-rough");
        self.finish.fingerprint(h);
        h.write_f64(self.top_level);
        h.write_f64(self.stepdown);
    }
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::chart::CylinderChart;
    use chipwise_cutter::Cutter;
    use chipwise_geom::{Point3, Unit3, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;

    use super::*;

    const REFERENCE: f64 = 12.0;

    fn generate(finish: &RotaryFinish, shape: CutterShape) -> Result<Vec<Vec<Point2>>, PlanError> {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, REFERENCE, Unit3::Y).unwrap();
        let cutter = Cutter::new(shape, 6.0).unwrap();
        let passes = finish.generate(&PatternCtx {
            op: &OpId("finish".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        })?;
        Ok(passes
            .into_iter()
            .map(|pass| match pass {
                Pass::Chart {
                    info,
                    path,
                    projection,
                } => {
                    assert_eq!(info.depth, finish.level);
                    assert_eq!(projection, Some(Projection::ChartNormal));
                    path.segments
                        .first()
                        .map(|segment| segment.from())
                        .into_iter()
                        .chain(path.segments.iter().map(|segment| segment.to()))
                        .collect()
                }
                other => panic!("unexpected pass {other:?}"),
            })
            .collect())
    }

    fn finish(style: FinishStyle) -> RotaryFinish {
        RotaryFinish {
            style,
            axial: [2.0, 12.0],
            start_arc: 1.0,
            level: -6.0,
            envelope_radius: 10.0,
            stepover: Stepover::Cusp(0.01),
            direction: LineDirection::OneWay,
        }
    }

    const BALL: CutterShape = CutterShape::Ball { diameter: 4.0 };

    #[test]
    fn cusp_sets_the_spacing_along_and_around_the_axis() {
        let period = std::f64::consts::TAU * REFERENCE;
        // Along the axis: chord of a 2 mm nose for a 0.01 mm cusp.
        let along = 2.0 * (0.01_f64 * (4.0 - 0.01)).sqrt();
        let rings = generate(&finish(FinishStyle::Rings), BALL).unwrap();
        let rows = (10.0 / along).ceil();
        assert_eq!(rings.len(), rows as usize + 1);
        for (row, ring) in rings.iter().enumerate() {
            let u = 2.0 + 10.0 * row as f64 / rows;
            assert!((ring[0].x - u).abs() < 1e-12 && (ring[1].x - u).abs() < 1e-12);
            assert_eq!([ring[0].y, ring[1].y], [1.0, 1.0 + period]);
        }
        // Around the axis the convex surface needs a shorter step.
        let around = (8.0_f64 * 0.01 * 2.0 * 10.0 / 12.0).sqrt();
        assert!(around < along);
        let lines = generate(&finish(FinishStyle::Axial), BALL).unwrap();
        let columns = (std::f64::consts::TAU * 10.0 / around).ceil();
        assert_eq!(lines.len(), columns as usize);
        let spacing = lines[1][0].y - lines[0][0].y;
        assert!((spacing - period / columns).abs() < 1e-12);
        // The spacing on the envelope surface does not exceed the request.
        assert!(spacing * 10.0 / REFERENCE <= around + 1e-12);
        assert!(
            lines
                .iter()
                .all(|line| line[0].x == 2.0 && line[1].x == 12.0)
        );
    }

    #[test]
    fn helix_is_one_pass_that_turns_one_way_with_a_ring_at_each_end() {
        let period = std::f64::consts::TAU * REFERENCE;
        let passes = generate(&finish(FinishStyle::Helix), BALL).unwrap();
        let [path] = passes.as_slice() else {
            panic!("expected one pass");
        };
        let along = 2.0 * (0.01_f64 * (4.0 - 0.01)).sqrt();
        let turns = (10.0 / along).ceil();
        assert_eq!(path.len(), 4);
        assert_eq!(
            (path[0].x, path[1].x, path[2].x, path[3].x),
            (2.0, 2.0, 12.0, 12.0)
        );
        assert!(path.windows(2).all(|pair| pair[1].y > pair[0].y));
        assert!((path[1].y - path[0].y - period).abs() < 1e-9);
        assert!((path[2].y - path[1].y - turns * period).abs() < 1e-9);
        assert!((path[3].y - path[2].y - period).abs() < 1e-9);
        // The pitch never exceeds the cusp spacing.
        assert!(10.0 / turns <= along);
    }

    #[test]
    fn zigzag_alternates_and_bad_requests_are_refused() {
        let zigzag = RotaryFinish {
            direction: LineDirection::Zigzag,
            stepover: Stepover::Distance(2.5),
            ..finish(FinishStyle::Rings)
        };
        let rings = generate(&zigzag, CutterShape::Flat { diameter: 4.0 }).unwrap();
        assert_eq!(rings.len(), 5);
        assert!(rings[0][1].y > rings[0][0].y && rings[1][1].y < rings[1][0].y);
        let flat = generate(
            &finish(FinishStyle::Rings),
            CutterShape::Flat { diameter: 4.0 },
        );
        assert!(flat.unwrap_err().to_string().contains("stepover distance"));
        for bad in [
            RotaryFinish {
                axial: [5.0, 5.0],
                ..finish(FinishStyle::Rings)
            },
            RotaryFinish {
                level: -REFERENCE,
                ..finish(FinishStyle::Rings)
            },
            RotaryFinish {
                stepover: Stepover::Cusp(3.0),
                ..finish(FinishStyle::Rings)
            },
        ] {
            assert!(generate(&bad, BALL).is_err(), "{bad:?}");
        }
    }
}

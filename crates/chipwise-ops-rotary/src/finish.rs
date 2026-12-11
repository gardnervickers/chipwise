//! Finishing passes around a rotary axis: rings, one continuous helix, or
//! lines along the axis.
//!
//! The pattern only lays out guides on a cylinder chart. The pipeline's
//! axis policy chooses the tool direction at each guide point, and the
//! contact engine drops the real cutter along the chart normal, so the
//! result is gouge-free on shapes that are not round, such as a cam lobe.

use chipwise_camcore::{
    chart::OffsetModel,
    link::{LinkOptions, OrderingMode, StockLinking},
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

/// Finish the surface inside an axial range, all the way around the axis
/// or over one sector of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryFinish {
    /// Layout of the guides.
    pub style: FinishStyle,
    /// First and last chart position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Chart arc position where rings and the helix start, in millimetres.
    pub start_arc: f64,
    /// Chart arc length from `start_arc` to finish, in millimetres, or
    /// `None` for whole turns. A sector shorter than a turn leaves the rest
    /// of the turn untouched.
    pub sweep: Option<f64>,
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
    /// Chart arc a sector's rings run on past its start and its end edge
    /// before turning back, in millimetres: the cutter's radius past an open
    /// edge, as Fusion's passes run off, and zero at a wall.
    pub run_off: [f64; 2],
}

/// Uncovered arcs narrower than this, in radians, count as covered.
const SECTOR_GAP_RAD: f64 = 1e-6;

/// The smallest sector about the axis that holds a set of triangles, as a
/// start angle in `[0, 2π)` and a sweep, both in radians. Each triangle is
/// given by its corners' angles about the axis. `None` when the triangles go
/// all the way around, or when there are none.
pub fn covered_sector(triangles: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 2]> {
    use std::f64::consts::TAU;
    // Each triangle spans the circle except its corners' widest gap.
    let mut spans = Vec::new();
    for angles in triangles {
        let mut corners = angles.map(|angle| angle.rem_euclid(TAU));
        corners.sort_by(f64::total_cmp);
        let gaps = [
            corners[1] - corners[0],
            corners[2] - corners[1],
            corners[0] + TAU - corners[2],
        ];
        let widest = (0..3).max_by(|&a, &b| gaps[a].total_cmp(&gaps[b]))?;
        let start = corners[(widest + 1) % 3];
        let end = start + TAU - gaps[widest];
        if end > TAU {
            spans.extend([[start, TAU], [0.0, end - TAU]]);
        } else {
            spans.push([start, end]);
        }
    }
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let first = spans.first()?[0];
    // The widest stretch of the circle no triangle covers.
    let mut reach = first;
    let mut widest = [0.0, 0.0];
    for [start, end] in spans {
        if start - reach > widest[1] - widest[0] {
            widest = [reach, start];
        }
        reach = reach.max(end);
    }
    if first + TAU - reach > widest[1] - widest[0] {
        widest = [reach, first + TAU];
    }
    let gap = widest[1] - widest[0];
    (gap > SECTOR_GAP_RAD).then(|| [widest[1].rem_euclid(TAU), TAU - gap])
}

/// Cut in the generated order, which is already the shortest way through.
/// A finish takes off only its allowance, so its links are judged against
/// the stock it starts from, through the local box cache: rolling the stock
/// batch by batch and sweeping each turning piece against the whole stock
/// mesh took minutes on the bearing block.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        ordering: OrderingMode::AsGiven,
        stock_linking: StockLinking::Incoming,
        local_stock_clearance: true,
        ..LinkOptions::default()
    }
}

impl RotaryFinish {
    /// The sector's chart arc length, or `None` for whole turns. A sector
    /// of a turn or more is a whole turn.
    fn sector(&self, ctx: &PatternCtx<'_>, period: f64) -> Result<Option<f64>, PlanError> {
        match self.sweep {
            None => Ok(None),
            Some(sweep) if sweep.is_finite() && sweep >= period => Ok(None),
            Some(sweep) if sweep.is_finite() && sweep > 0.0 => Ok(Some(sweep)),
            Some(_) => Err(Self::error(
                ctx,
                PlanErrorKind::InvalidInput,
                "The sector must be finite and positive.",
            )),
        }
    }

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
        self.generate_at(ctx, None)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        self.write_fingerprint(h);
    }
}

impl RotaryFinish {
    /// Positions of the rows along the axis: the given ones, or evenly at
    /// the stepover.
    fn positions(
        &self,
        ctx: &PatternCtx<'_>,
        along: f64,
        placed: Option<&[f64]>,
    ) -> Result<Vec<f64>, PlanError> {
        let [first, last] = self.axial;
        if let Some(placed) = placed {
            let increasing = placed.windows(2).all(|pair| pair[0] < pair[1]);
            if placed.len() < 2
                || !increasing
                || placed.first() != Some(&first)
                || placed.last() != Some(&last)
            {
                return Err(Self::error(
                    ctx,
                    PlanErrorKind::InvalidInput,
                    "Placed rows must increase from the first to the last axial position.",
                ));
            }
            return Ok(placed.to_vec());
        }
        let rows = ((last - first) / along).ceil().max(1.0);
        if rows > MAX_PASSES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the surface.",
            ));
        }
        let rows = rows as u32;
        Ok((0..=rows)
            .map(|row| first + (last - first) * f64::from(row) / f64::from(rows))
            .collect())
    }

    fn generate_at(
        &self,
        ctx: &PatternCtx<'_>,
        placed: Option<&[f64]>,
    ) -> Result<Vec<Pass>, PlanError> {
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
        let sweep = self.sector(ctx, period)?;
        let positions = self.positions(ctx, along, placed)?;
        // Chart arc is measured at the reference radius.
        let columns = match sweep {
            None => (std::f64::consts::TAU * self.envelope_radius / around)
                .ceil()
                .max(3.0),
            Some(sweep) => (sweep * self.envelope_radius / reference / around)
                .ceil()
                .max(1.0),
        };
        if columns > MAX_PASSES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the surface.",
            ));
        }
        let columns = columns as u32;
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
            // Zigzag arcs across a sector join end to end, stepping along
            // the axis at its edges, so the tool stays down throughout.
            // Each arc is its own pass, starting with the step onto it where
            // the arc before ended, so the arcs are located and checked in
            // parallel and the linker joins them where they meet.
            FinishStyle::Rings if self.direction == LineDirection::Zigzag && sweep.is_some() => {
                let [before, after] = self.run_off;
                let (start, end) = (start - before, start + sweep.unwrap_or(period) + after);
                let mut previous: Option<Point2> = None;
                for (row, &u) in (0_u32..).zip(&positions) {
                    let mut arc = [Point2::new(u, start), Point2::new(u, end)];
                    if reverse(row) {
                        arc.reverse();
                    }
                    let points = previous.into_iter().chain(arc).collect();
                    previous = Some(arc[1]);
                    push(points, false)?;
                }
            }
            FinishStyle::Rings => {
                for (row, &u) in (0_u32..).zip(&positions) {
                    let end = start + sweep.unwrap_or(period);
                    let mut ring = vec![Point2::new(u, start), Point2::new(u, end)];
                    if reverse(row) {
                        ring.reverse();
                    }
                    push(ring, reverse(row))?;
                }
            }
            FinishStyle::Helix if sweep.is_some() => {
                return Err(invalid(
                    "A helix runs whole turns. Finish a sector with rings or axial lines.",
                ));
            }
            FinishStyle::Helix => {
                // A full ring at each end finishes the ends the helix leaves.
                // Placed rows take a turn each; even rows are one line.
                let mut helix = vec![Point2::new(first, start)];
                if placed.is_some() {
                    for (turn, &u) in (1_u32..).zip(&positions) {
                        helix.push(Point2::new(u, start + period * f64::from(turn)));
                    }
                } else {
                    helix.push(Point2::new(first, start + period));
                    helix.push(Point2::new(last, start + period * positions.len() as f64));
                }
                let turns = positions.len() as f64;
                helix.push(Point2::new(last, start + period * (1.0 + turns)));
                push(helix, false)?;
            }
            FinishStyle::Axial => {
                // A sector has a line on each of its edges.
                let (span, lines) = match sweep {
                    None => (period, columns),
                    Some(sweep) => (sweep, columns + 1),
                };
                for column in 0..lines {
                    let v = start + span * f64::from(column) / f64::from(columns);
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

    fn write_fingerprint(&self, h: &mut FingerprintHasher) {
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
        if let Some(sweep) = self.sweep {
            h.write_str("sector");
            h.write_f64(sweep);
        }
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
        if layout.sweep.is_some() {
            return Err(invalid("Rotary roughing runs whole turns."));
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

/// Lines along the axis that all cut the same way. After each line the
/// tool rises clear of the part past the line's end, travels back above
/// the part while the rotary turns to the next line, and ramps down along
/// the next line before its start: a little air instead of a retract to
/// the clearance height and a fresh entry for every line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OneWayLines {
    /// The lines' layout; its style must be axial and its direction one way.
    pub finish: RotaryFinish,
    /// Chart level clear of the part and the stock, where the tool travels
    /// back between lines.
    pub clear_level: f64,
    /// Distance along the axis over which the tool ramps down into a line
    /// and rises out of one, in millimetres.
    pub ramp_length: f64,
}

impl Pattern for OneWayLines {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid =
            |message: &str| RotaryFinish::error(ctx, PlanErrorKind::InvalidInput, message);
        let layout = RotaryFinish {
            style: FinishStyle::Axial,
            direction: LineDirection::OneWay,
            ..self.finish
        };
        let level = layout.level;
        if !(self.clear_level.is_finite() && self.clear_level > level) {
            return Err(invalid(
                "The travel level must be above the finishing level.",
            ));
        }
        if !(self.ramp_length.is_finite() && self.ramp_length > 0.0) {
            return Err(invalid("The ramp length must be positive."));
        }
        let lines: Vec<f64> = layout
            .generate(ctx)?
            .iter()
            .filter_map(|pass| match pass {
                Pass::Chart { path, .. } => path.segments.first().map(|segment| segment.from().y),
                _ => None,
            })
            .collect();
        let [first, last] = layout.axial;
        let (before, after) = (first - self.ramp_length, last + self.ramp_length);
        let mut points = Vec::new();
        let mut depths = Vec::new();
        let mut kinds = Vec::new();
        let mut push = |point: Point2, depth: f64, kind: Option<MoveKind>| {
            points.push(point);
            depths.push(depth);
            kinds.extend(kind);
        };
        for (index, &arc) in lines.iter().enumerate() {
            if index == 0 {
                push(Point2::new(before, arc), self.clear_level, None);
            } else {
                // Back above the part, turning to this line. A pattern only
                // cuts; up here the move cuts air.
                push(
                    Point2::new(before, arc),
                    self.clear_level,
                    Some(MoveKind::Cut),
                );
            }
            push(Point2::new(first, arc), level, Some(MoveKind::Ramp));
            push(Point2::new(last, arc), level, Some(MoveKind::Cut));
            push(
                Point2::new(after, arc),
                self.clear_level,
                Some(MoveKind::Cut),
            );
        }
        let segments = points
            .windows(2)
            .map(|pair| Seg2::Line {
                from: pair[0],
                to: pair[1],
            })
            .collect();
        let mut info = PassInfo::cut(0, level);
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
        h.write_str("chipwise/rotary-one-way-lines");
        self.finish.write_fingerprint(h);
        h.write_f64(self.clear_level);
        h.write_f64(self.ramp_length);
    }
}

/// Descent of an entry ramp along a row on the surface it comes down to,
/// as rise over run: three degrees.
const RAMP_SLOPE: f64 = 0.052_407_779_283_041_2;
/// Coarse and fine steps of the scan down for the top of the stock, in mm.
const STOCK_SCAN_MM: [f64; 2] = [0.5, 0.05];
/// Chart arc between the end of an entry ramp's descent and the start of
/// its row, where the guide drops from the surface to the row's level and
/// the tool stays on the part, in millimetres.
const RAMP_LANDING_MM: f64 = 0.05;
/// Most times the ramp's footprint grows to take in stock it meets.
const RAMP_FIT_ROUNDS: usize = 6;

/// Where a row comes down onto the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowEntry {
    /// Chart level of the tool on the part where the row starts.
    pub surface: f64,
    /// Chart level clear of all stock: where a ramp starts when the stock
    /// is not known.
    pub ceiling: f64,
}

/// Chart points of a ramp onto a row: from just above the stock, down
/// along the row at [RAMP_SLOPE] on the surface, to where the row starts at
/// `level`. The first point is where the tool arrives through air. The
/// ramp runs at most `longest` of chart arc before the start.
fn ramp_in(
    ctx: &PatternCtx<'_>,
    reference: f64,
    start: Point2,
    level: f64,
    entry: RowEntry,
    longest: f64,
) -> Result<Vec<(Point2, f64)>, PlanError> {
    let surface = entry.surface.max(level);
    // Chart arc is measured at the reference radius; the slope holds on
    // the surface.
    let run = |rise: f64| {
        (rise / RAMP_SLOPE * reference / (reference + surface).max(f64::EPSILON)).min(longest)
    };
    let mut span = run(RAMP_START_MM);
    let mut top = surface;
    for _ in 0..RAMP_FIT_ROUNDS {
        top = stock_top(
            ctx,
            start.x,
            [start.y - span, start.y],
            surface,
            entry.ceiling.max(surface),
        )?;
        let needed = run((top + RAMP_START_MM).min(entry.ceiling) - surface);
        if needed <= span {
            break;
        }
        span = needed;
    }
    // Just above the stock, and no higher than where no stock stands.
    let high = (top + RAMP_START_MM).min(entry.ceiling.max(surface + RAMP_START_MM));
    let run = run(high - surface).max(2.0 * RAMP_LANDING_MM);
    let mut points = vec![(Point2::new(start.x, start.y - run), high)];
    if surface > level {
        points.push((Point2::new(start.x, start.y - RAMP_LANDING_MM), surface));
    }
    points.push((start, level));
    Ok(points)
}

/// The highest chart level from `ceiling` down to `floor` holding stock
/// within the cutter's radius of the row at `along` between two arcs:
/// `ceiling` without incoming stock, and `floor` where none stands.
fn stock_top(
    ctx: &PatternCtx<'_>,
    along: f64,
    arcs: [f64; 2],
    floor: f64,
    ceiling: f64,
) -> Result<f64, PlanError> {
    let Some(stock) = ctx.stock else {
        return Ok(ceiling);
    };
    let reach = ctx.cutter.profile().max_radius();
    let pitch = stock
        .sampling_pitch()
        .unwrap_or(STOCK_SCAN_MM[1])
        .max(STOCK_SCAN_MM[1]);
    let holds = |depth: f64| -> Result<bool, PlanError> {
        for x in [along - reach, along, along + reach] {
            let found = stock
                .material_intervals_on(
                    ctx.chart,
                    depth,
                    x,
                    [arcs[0] - reach, arcs[1] + reach],
                    pitch,
                )
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::StockSectionLimit,
                        error.to_string(),
                    )
                })?;
            if !found.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    // Down in coarse steps to the first level holding stock, then up in
    // fine steps to its top.
    let mut depth = ceiling;
    while !holds(depth)? {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if depth <= floor {
            return Ok(floor);
        }
        depth = (depth - STOCK_SCAN_MM[0]).max(floor);
    }
    let mut empty = (depth + STOCK_SCAN_MM[0]).min(ceiling);
    if empty <= depth {
        return Ok(ceiling);
    }
    while empty - depth > STOCK_SCAN_MM[1] {
        let middle = 0.5 * (depth + empty);
        if holds(middle)? {
            depth = middle;
        } else {
            empty = middle;
        }
    }
    Ok(empty)
}

/// Arcs across a sector of the bar at given rows along the axis, each
/// entered by a ramp along it from just above the stock. Arcs that cut one
/// way rise clear past the sector's far edge, travel back above the bar
/// while the rotary turns, and come down onto the next row the same way:
/// a little air instead of a retract to the clearance and a fresh entry
/// for every row. Arcs that alternate step along the axis at the edges.
#[derive(Debug, Clone, PartialEq)]
pub struct SectorRows {
    /// The layout; its style is unused and its sweep must be a sector.
    pub finish: RotaryFinish,
    /// Row positions along the axis, increasing, from the first position
    /// of the axial range to its last.
    pub rows: Vec<f64>,
    /// Where each row comes down onto the surface, one per row.
    pub entries: Vec<RowEntry>,
    /// Chart level clear of the part and the stock, where one-way arcs
    /// travel back.
    pub clear_level: f64,
}

impl Pattern for SectorRows {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid =
            |message: &str| RotaryFinish::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary finishing needs a cylinder chart."));
        };
        let layout = RotaryFinish {
            style: FinishStyle::Rings,
            direction: LineDirection::OneWay,
            ..self.finish
        };
        let level = layout.level;
        let one_way = self.finish.direction != LineDirection::Zigzag;
        if !(self.clear_level.is_finite() && self.clear_level > level) {
            return Err(invalid(
                "The travel level must be above the finishing level.",
            ));
        }
        if self.entries.len() != self.rows.len() {
            return Err(invalid("Give one entry for each row."));
        }
        // The arcs of every row, each from its start to its end, running on
        // past the sector's open edges.
        let [before, after] = self.finish.run_off;
        let arcs: Vec<[Point2; 2]> = layout
            .generate_at(ctx, Some(&self.rows))?
            .iter()
            .filter_map(|pass| match pass {
                Pass::Chart { path, .. } => {
                    let [from, to] = [path.segments.first()?.from(), path.segments.last()?.to()];
                    Some([
                        Point2::new(from.x, from.y - before),
                        Point2::new(to.x, to.y + after),
                    ])
                }
                _ => None,
            })
            .collect();
        if arcs.len() != self.rows.len() {
            return Err(invalid("A sector needs one arc for each row."));
        }
        if arcs.iter().any(|[from, to]| to.y <= from.y) {
            return Err(invalid("Rotary finishing needs a sector of a turn."));
        }
        let period = std::f64::consts::TAU * reference;
        let longest = 0.5 * period;
        let mut points = Vec::new();
        let mut depths = Vec::new();
        let mut kinds = Vec::new();
        let mut push = |point: Point2, depth: f64, kind: Option<MoveKind>| {
            points.push(point);
            depths.push(depth);
            kinds.extend(kind);
        };
        for (index, (&[from, to], &entry)) in arcs.iter().zip(&self.entries).enumerate() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let [from, to] = if !one_way && index % 2 == 1 {
                [to, from]
            } else {
                [from, to]
            };
            if index > 0 && !one_way {
                // Along the axis at the edge onto the next arc.
                push(from, level, Some(MoveKind::Cut));
            } else {
                let mut ramp = ramp_in(ctx, reference, from, level, entry, longest)?;
                if index == 0 {
                    // The first row's ramp starts where the tool arrives.
                    let (point, depth) = ramp.remove(0);
                    push(point, depth, None);
                } else {
                    // Down through air from the travel level, as steep as
                    // the ramp is shallow, to just above the stock.
                    let (point, depth) = ramp.remove(0);
                    let drop = (self.clear_level - depth).max(RAMP_LANDING_MM);
                    push(
                        Point2::new(point.x, point.y - drop),
                        self.clear_level,
                        Some(MoveKind::Cut),
                    );
                    push(point, depth, Some(MoveKind::Cut));
                }
                for (point, depth) in ramp {
                    push(point, depth, Some(MoveKind::Ramp));
                }
            }
            push(to, level, Some(MoveKind::Cut));
            if one_way && index + 1 < arcs.len() {
                // Up off the far edge as steeply as down onto the start,
                // then back above the bar to the next row's ramp.
                let rise = (self.clear_level - entry.surface.max(level)).max(RAMP_LANDING_MM);
                push(
                    Point2::new(to.x, to.y + rise),
                    self.clear_level,
                    Some(MoveKind::Cut),
                );
            }
        }
        let mut info = PassInfo::cut(0, level);
        info.prepared_entry = true;
        Ok(segment_passes(info, &points, &depths, kinds))
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-sector-rows");
        self.finish.write_fingerprint(h);
        for (&row, entry) in self.rows.iter().zip(&self.entries) {
            h.write_f64(row);
            h.write_f64(entry.surface);
            h.write_f64(entry.ceiling);
        }
        h.write_f64(self.clear_level);
    }
}

/// One pass for each segment of a chart path, each starting where the one
/// before ended, so the segments are located and checked in parallel and
/// the linker joins them where they meet. `kinds` holds one per segment.
fn segment_passes(
    info: PassInfo,
    points: &[Point2],
    depths: &[f64],
    kinds: Vec<MoveKind>,
) -> Vec<Pass> {
    points
        .windows(2)
        .zip(depths.windows(2))
        .zip(kinds)
        .enumerate()
        .map(|(index, ((pair, depths), kind))| Pass::Chart {
            info: PassInfo {
                id: index as u32,
                ..info
            },
            path: ChartPath {
                segments: vec![Seg2::Line {
                    from: pair[0],
                    to: pair[1],
                }],
                depths: Some(depths.to_vec()),
                intent: Some(vec![SegmentIntent {
                    kind: Some(kind),
                    feed: None,
                }]),
            },
            projection: Some(Projection::ChartNormal),
        })
        .collect()
}

/// Finish all the way round in one continuous cut that leaves no seam: a
/// ramp along the turn from just above the stock onto the surface, a ring, a
/// helix to the far end and a ring. The rotary turns one way throughout,
/// so no reversal or step along the axis marks the surface.
#[derive(Debug, Clone, PartialEq)]
pub struct HelicalFinish {
    /// The layout: axial range, start arc, level, envelope and stepover.
    /// Its style and sector are unused.
    pub finish: RotaryFinish,
    /// Chart level of the material surface the ramp starts above when the
    /// incoming stock is not known.
    pub top_level: f64,
    /// Chart level of the tool on the part where the helix starts.
    pub surface: f64,
    /// Positions along the axis the helix takes a turn to each of, such as
    /// rows placed from the cutter's profile, or `None` for an even pitch
    /// at the stepover.
    pub rows: Option<Vec<f64>>,
}

impl Pattern for HelicalFinish {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid =
            |message: &str| RotaryFinish::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary finishing needs a cylinder chart."));
        };
        let layout = RotaryFinish {
            style: FinishStyle::Helix,
            sweep: None,
            ..self.finish
        };
        if !(self.top_level.is_finite() && self.surface.is_finite()) {
            return Err(invalid("The material surface must be finite."));
        }
        let Some(Pass::Chart { mut info, path, .. }) = layout
            .generate_at(ctx, self.rows.as_deref())?
            .into_iter()
            .next()
        else {
            return Err(invalid("The helix did not produce chart geometry."));
        };
        let level = layout.level;
        let helix: Vec<Point2> = path
            .segments
            .first()
            .map(|segment| segment.from())
            .into_iter()
            .chain(path.segments.iter().map(|segment| segment.to()))
            .collect();
        // Down along the turn from just above the stock, at most one turn,
        // arriving where the first ring starts. No piece of the ramp spans
        // more than a quarter turn.
        let period = std::f64::consts::TAU * reference;
        let start = helix[0];
        let entry = RowEntry {
            surface: self.surface,
            ceiling: self.top_level.max(level) + RAMP_START_MM,
        };
        let ramp = ramp_in(ctx, reference, start, level, entry, period)?;
        let mut points = vec![ramp[0].0];
        let mut depths = vec![ramp[0].1];
        let mut kinds = Vec::new();
        for pair in ramp.windows(2) {
            let ((from, high), (to, low)) = (pair[0], pair[1]);
            let pieces = ((to.y - from.y) / (0.25 * period)).ceil().max(1.0) as u32;
            for piece in 1..=pieces {
                let t = f64::from(piece) / f64::from(pieces);
                if piece < pieces || to != start {
                    points.push(from + (to - from) * t);
                    depths.push(high + (low - high) * t);
                }
                kinds.push(MoveKind::Ramp);
            }
        }
        for (index, point) in helix.iter().copied().enumerate() {
            // The helix turn by turn, on the same line in the chart.
            if index == 2 {
                let from = helix[1];
                let turns = ((point.y - from.y) / period).round().max(1.0);
                for turn in 1..turns as u32 {
                    let t = f64::from(turn) / turns;
                    points.push(from + (point - from) * t);
                    depths.push(level);
                    kinds.push(MoveKind::Cut);
                }
            }
            points.push(point);
            depths.push(level);
            if index > 0 {
                kinds.push(MoveKind::Cut);
            }
        }
        info.prepared_entry = true;
        Ok(segment_passes(info, &points, &depths, kinds))
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-helical-finish");
        self.finish.fingerprint(h);
        h.write_f64(self.top_level);
        h.write_f64(self.surface);
        if let Some(rows) = &self.rows {
            h.write_str("placed-rows");
            for &row in rows {
                h.write_f64(row);
            }
        }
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
            sweep: None,
            level: -6.0,
            envelope_radius: 10.0,
            stepover: Stepover::Cusp(0.01),
            direction: LineDirection::OneWay,
            run_off: [0.0, 0.0],
        }
    }

    const BALL: CutterShape = CutterShape::Ball { diameter: 4.0 };

    /// Links are judged against the stock the finish starts from, through
    /// the local box cache. Rolling the stock batch by batch and sweeping
    /// each turning piece against the whole stock mesh took minutes on the
    /// bearing block.
    #[test]
    fn links_are_judged_against_the_incoming_stock_through_the_box_cache() {
        let options = link_options();
        assert_eq!(options.stock_linking, StockLinking::Incoming);
        assert!(options.local_stock_clearance);
    }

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
    fn a_sector_finishes_only_its_arc() {
        let quarter = 0.5 * std::f64::consts::PI * REFERENCE;
        let sector = RotaryFinish {
            sweep: Some(quarter),
            direction: LineDirection::Zigzag,
            stepover: Stepover::Distance(2.5),
            ..finish(FinishStyle::Rings)
        };
        // Zigzag arcs are passes that each start where the arc before
        // ended, stepping along the axis at the edges.
        let arcs = generate(&sector, BALL).unwrap();
        assert_eq!(arcs.len(), 5);
        assert_eq!(arcs[0].len(), 2);
        assert!(
            arcs.windows(2)
                .all(|pair| pair[1].len() == 3 && pair[1][0] == pair[0][pair[0].len() - 1])
        );
        let rings: Vec<Point2> = arcs
            .iter()
            .enumerate()
            .flat_map(|(index, arc)| arc[usize::from(index > 0)..].to_vec())
            .collect();
        assert_eq!(rings.len(), 10);
        let ys: Vec<f64> = rings.iter().map(|point| point.y).collect();
        assert_eq!(ys[..4], [1.0, 1.0 + quarter, 1.0 + quarter, 1.0]);
        assert!(
            rings
                .windows(2)
                .all(|pair| { (pair[0].x == pair[1].x) != (pair[0].y == pair[1].y) })
        );
        // One-way arcs are separate passes over the same arc.
        let one_way = generate(
            &RotaryFinish {
                direction: LineDirection::OneWay,
                ..sector
            },
            BALL,
        )
        .unwrap();
        assert_eq!(one_way.len(), 5);
        assert!(
            one_way
                .iter()
                .all(|arc| [arc[0].y, arc[1].y] == [1.0, 1.0 + quarter])
        );
        // Axial lines run on both edges of the sector and between them.
        let lines = generate(
            &RotaryFinish {
                style: FinishStyle::Axial,
                ..sector
            },
            BALL,
        )
        .unwrap();
        let ys: Vec<f64> = lines.iter().map(|line| line[0].y).collect();
        assert_eq!(ys.first(), Some(&1.0));
        assert!((ys.last().unwrap() - (1.0 + quarter)).abs() < 1e-12);
        // 2.5 mm apart on the 10 mm envelope over a quarter turn.
        let columns = (0.5 * std::f64::consts::PI * 10.0 / 2.5).ceil() as usize;
        assert_eq!(lines.len(), columns + 1);
        // A helix only runs whole turns; a turn or more is a whole turn.
        let helix = generate(
            &RotaryFinish {
                style: FinishStyle::Helix,
                ..sector
            },
            BALL,
        );
        assert!(helix.unwrap_err().to_string().contains("whole turns"));
        let whole = RotaryFinish {
            sweep: Some(std::f64::consts::TAU * REFERENCE),
            ..sector
        };
        assert_eq!(
            generate(&whole, BALL).unwrap(),
            generate(
                &RotaryFinish {
                    sweep: None,
                    ..sector
                },
                BALL
            )
            .unwrap()
        );
        for bad in [0.0, -1.0, f64::NAN] {
            let bad = RotaryFinish {
                sweep: Some(bad),
                ..sector
            };
            assert!(generate(&bad, BALL).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn covered_sector_is_the_complement_of_the_widest_gap() {
        use std::f64::consts::{PI, TAU};
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // A strip of triangles across the seam, from -30 to 60 degrees.
        let strip: Vec<[f64; 3]> = (0..9)
            .map(|i| {
                let a = (-30.0 + 10.0 * f64::from(i)).to_radians();
                let b = a + 10f64.to_radians();
                [a, b, a]
            })
            .collect();
        let [start, sweep] = covered_sector(strip.clone()).unwrap();
        assert!(close(start, TAU - PI / 6.0) && close(sweep, PI / 2.0));
        // Two patches leave the widest gap between them uncovered.
        let patches = [[0.0, 0.2, 0.1], [2.0, 2.2, 2.1]];
        let [start, sweep] = covered_sector(patches).unwrap();
        assert!(close(start, 0.0) && close(sweep, 2.2));
        // A ring of triangles has no sector.
        let ring = (0..12).map(|i| {
            let a = f64::from(i) * TAU / 12.0;
            [a, a + TAU / 12.0, a]
        });
        assert_eq!(covered_sector(ring), None);
        assert_eq!(covered_sector([]), None);
    }

    #[test]
    fn a_helical_finish_ramps_in_and_turns_one_way_with_no_seam() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, REFERENCE, Unit3::Y).unwrap();
        let cutter = Cutter::new(BALL, 6.0).unwrap();
        let finish = HelicalFinish {
            finish: finish(FinishStyle::Rings),
            top_level: -5.0,
            surface: -5.5,
            rows: None,
        };
        let passes = finish
            .generate(&PatternCtx {
                op: &OpId("finish".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            })
            .unwrap();
        // One segment per pass, each starting where the one before ended.
        let mut segments = Vec::new();
        let mut depths = Vec::new();
        let mut ramps = 0;
        for pass in &passes {
            let Pass::Chart { info, path, .. } = pass else {
                panic!("chart passes: {passes:?}");
            };
            assert!(info.prepared_entry);
            assert_eq!(info.id as usize, segments.len());
            let [segment] = path.segments[..] else {
                panic!("one segment: {path:?}");
            };
            if let Some(previous) = segments.last().map(|segment: &Seg2| segment.to()) {
                assert_eq!(segment.from(), previous);
            }
            segments.push(segment);
            depths.push(path.depths.as_ref().unwrap()[0]);
            let kind = path.intent.as_ref().unwrap()[0].kind;
            if kind == Some(MoveKind::Ramp) {
                assert_eq!(ramps, segments.len() - 1, "the ramp comes first");
                ramps += 1;
            }
        }
        // Without known stock, a ramp from just above the material down to
        // the part's surface at the ramp's slope, then the level throughout.
        // No piece of it spans more than a quarter turn.
        assert_eq!(depths[0], -5.0 + RAMP_START_MM);
        let landing = depths.iter().position(|depth| *depth == -5.5).unwrap();
        assert_eq!(ramps, landing + 1);
        let run = segments[landing].from().y + RAMP_LANDING_MM - segments[0].from().y;
        let on_surface = run * (REFERENCE - 5.5) / REFERENCE;
        assert!((1.0 / on_surface - RAMP_SLOPE).abs() < 1e-9, "{run}");
        let period = std::f64::consts::TAU * REFERENCE;
        assert!(
            segments[..landing]
                .iter()
                .all(|s| s.to().y - s.from().y <= 0.25 * period + 1e-9)
        );
        assert!(depths[ramps..].iter().all(|depth| *depth == -6.0));
        // The arc only ever increases: the rotary never reverses, and the
        // only steps along the axis are the helix's own pitch.
        let mut arc = f64::NEG_INFINITY;
        for segment in &segments {
            assert!(segment.to().y > segment.from().y, "{segment:?}");
            assert!(segment.from().y >= arc);
            arc = segment.to().y;
        }
        // The helix comes turn by turn.
        let turns = &segments[ramps + 1..segments.len() - 1];
        assert!(turns.len() > 1);
        assert!(
            turns
                .iter()
                .all(|turn| (turn.to().y - turn.from().y - period).abs() < 1e-9)
        );
    }

    /// One-way arcs across a sector come down onto each row along it from
    /// just above the stock, cut it, rise off its far edge and travel back
    /// above the bar: the rotary turns back with the tool just clear, never
    /// out at a retract height.
    #[test]
    fn one_way_sector_arcs_ramp_on_along_the_row_and_travel_back_just_clear() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, REFERENCE, Unit3::Y).unwrap();
        let cutter = Cutter::new(BALL, 6.0).unwrap();
        let rows = vec![2.0, 7.0, 12.0];
        let entry = RowEntry {
            surface: -2.0,
            ceiling: -1.5,
        };
        let pattern = SectorRows {
            finish: RotaryFinish {
                sweep: Some(20.0),
                ..finish(FinishStyle::Rings)
            },
            entries: vec![entry; rows.len()],
            rows: rows.clone(),
            clear_level: -0.5,
        };
        let passes = pattern
            .generate(&PatternCtx {
                op: &OpId("finish".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            })
            .unwrap();
        let mut moves = Vec::new();
        for pass in &passes {
            let Pass::Chart { info, path, .. } = pass else {
                panic!("chart passes: {passes:?}");
            };
            assert!(info.prepared_entry);
            let [segment] = path.segments[..] else {
                panic!("one segment: {path:?}");
            };
            let depths = path.depths.as_ref().unwrap();
            let kind = path.intent.as_ref().unwrap()[0].kind.unwrap();
            if let Some(&(previous, _, _, _)) = moves.last() {
                let previous: Seg2 = previous;
                assert_eq!(segment.from(), previous.to());
            }
            moves.push((segment, depths[0], depths[1], kind));
        }
        let level = -6.0;
        // Every row: a ramp from just above the stock onto the surface at
        // the ramp's slope, landing where the arc starts.
        let ramps: Vec<_> = moves
            .iter()
            .filter(|(_, from, _, kind)| *kind == MoveKind::Ramp && *from > -2.0)
            .collect();
        assert_eq!(ramps.len(), rows.len());
        for &&(segment, from, to, _) in &ramps {
            assert_eq!((from, to), (-1.5, -2.0));
            assert!(segment.to().y > segment.from().y, "down along the cut");
            let run = (segment.to().y - segment.from().y) * (REFERENCE - 2.0) / REFERENCE;
            assert!((0.5 / run - RAMP_SLOPE).abs() < 1e-3, "{run}");
            assert!((segment.to().y - 1.0 + RAMP_LANDING_MM).abs() < 1e-9);
        }
        // Each row is one arc at the level across the sector, one way.
        let cuts: Vec<_> = moves
            .iter()
            .filter(|(_, from, to, kind)| *kind == MoveKind::Cut && *from == level && *to == level)
            .collect();
        assert_eq!(cuts.len(), rows.len());
        for (&&(segment, ..), &row) in cuts.iter().zip(&rows) {
            assert_eq!(segment.from(), Point2::new(row, 1.0));
            assert_eq!(segment.to(), Point2::new(row, 21.0));
        }
        // Between rows the tool is never above the travel level.
        assert!(moves.iter().all(|(_, from, to, _)| from.max(*to) <= -0.5));
        let back = moves
            .iter()
            .filter(|(segment, from, to, _)| {
                *from == -0.5 && *to == -0.5 && segment.to().y < segment.from().y
            })
            .count();
        assert_eq!(back, rows.len() - 1);
    }

    /// One-way lines along the axis are one pass: each line ramps in before
    /// its start, cuts to its end, rises clear past it and travels back
    /// above the part to the next line, always cutting the same way.
    #[test]
    fn one_way_lines_travel_back_above_the_part() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, REFERENCE, Unit3::Y).unwrap();
        let cutter = Cutter::new(BALL, 6.0).unwrap();
        let lines = OneWayLines {
            finish: RotaryFinish {
                stepover: Stepover::Distance(10.0),
                ..finish(FinishStyle::Axial)
            },
            clear_level: 1.0,
            ramp_length: 2.0,
        };
        let passes = lines
            .generate(&PatternCtx {
                op: &OpId("finish".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            })
            .unwrap();
        let [Pass::Chart { info, path, .. }] = passes.as_slice() else {
            panic!("one pass: {passes:?}");
        };
        assert!(info.prepared_entry);
        assert_eq!(path.intent.as_ref().unwrap().len(), path.segments.len());
        let depths = path.depths.as_ref().unwrap();
        // Cuts at the level all run from the start of the band to its end.
        for (segment, pair) in path.segments.iter().zip(depths.windows(2)) {
            if pair == [-6.0, -6.0] {
                assert_eq!((segment.from().x, segment.to().x), (2.0, 12.0));
            }
        }
        let cuts = depths
            .windows(2)
            .filter(|pair| *pair == [-6.0, -6.0])
            .count();
        assert_eq!(cuts, (std::f64::consts::TAU * 10.0 / 10.0).ceil() as usize);
        assert!(depths.iter().all(|&depth| depth == -6.0 || depth == 1.0));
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

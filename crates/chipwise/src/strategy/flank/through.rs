//! Emit through cuts in the operation's planar chart.
use super::{
    Division, Layering, Limits, LowerLayers, Mode, Refusal, RuledMode, RuledWall, refusal,
    ruled::Stroke, schedule_above_floor, schedule_layers,
};
use chipwise_camcore::{
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point3, PointIn, StandardChart, Unit3, UnitIn};
use chipwise_toolpath::{Feed, MoveKind, PoseSample};

/// Wall shape and contact construction in chart coordinates.
#[derive(Clone, Copy, Debug)]
pub enum Section<'a> {
    /// Extrude a (chart height, outward distance) profile, floor first.
    Extruded(&'a [(f64, f64)], Mode),
    /// One operation of a top-first sequence over the same extrusion.
    /// Each operation must use this same wall, cutter and splitting policy.
    /// The previous operation must be committed to the supplied stock.
    Layer {
        /// Complete profile in chart coordinates, floor first.
        profile: &'a [(f64, f64)],
        /// Where to place boundaries under the requested stepdown.
        division: Division,
        /// Contact construction in the first layer.
        top_mode: Mode,
        /// Allowed contact in deeper layers.
        lower: LowerLayers,
        /// Maximum neck and shank diameter below the holder in mm.
        shank_diameter: f64,
        /// Maximum previous leave including motion error in mm. The
        /// pattern adds the incoming stock sampling uncertainty.
        upper_leave: f64,
        /// Extra axial stock permitted at a layer interface, in mm.
        /// Zero requires clearance right through the shared face. Capped
        /// at the incoming sampling error. Must be less than a layer. Counts
        /// against flute reach in addition to the nominal stepdown.
        interface_stock: f64,
        /// Unique operation ids in execution order, one per layer.
        operations: &'a [String],
    },
    /// Vary the draft along the span with fixed or changing inclination.
    Ruled(RuledWall<'a>, RuledMode),
}

/// Alternating full-span passes with outside links or cutting turns at the edge.
///
/// Use a planar chart with X along the wall, Y outward and Z up from the
/// shoulder. The caller supplies a complete through section in that chart
/// and must require the entire span. This pattern does not discover faces
/// or trim cuts around obstacles. The first pass travels in positive X.
/// Use solver axes for varying inclinations. The chain must still resolve
/// the motion, including the proposed links, and check the assembly.
///
/// The stock projections bound the span, width and top. They cannot prove
/// stock coverage, engagement or whether the part matches the section.
/// Projections include the entire blank. A wide base can add air cuts and
/// tall stock outside the wall can rule out a full-depth proposal.
#[derive(Clone, Copy, Debug)]
pub struct ThroughWall<'a> {
    /// Complete through geometry and direction proposal.
    pub section: Section<'a>,
    /// Stock band and maximum lateral width.
    pub limits: Limits,
    /// Maximum nominal vertical step in chart mm. For [Section::Layer] this
    /// controls splitting. Allow for the requested interface stock when
    /// setting a hard axial engagement cap. Other sections must fit in a single layer.
    /// Tilted flute reach is checked separately against the actual tool.
    pub stepdown: f64,
    /// Minimum chart height above the floor for tilted cutting contacts, mm.
    pub tilt_clearance: f64,
    /// Cutting feed in mm/min.
    pub feed: f64,
    /// Feed requested for outside turns in mm/min.
    pub link_feed: f64,
    /// Where to connect consecutive upright floor cuts. Keep the pattern
    /// in order. A shortened turn depends on its previous stroke.
    pub floor_turns: FloorTurns,
    /// Extra distance beyond one radius in mm for full clearance.
    pub extension: f64,
}

/// Connections between consecutive upright floor strokes at the same
/// depth. All other transitions and both ends of the job stay outside.
#[derive(Clone, Copy, Debug)]
pub enum FloorTurns {
    /// Keep one radius plus the ordinary extension beyond stock.
    Outside,
    /// Use cutting feed transversely at the stock edge for an inward
    /// step of at most one radius. Requires both cutting directions.
    /// A turn of step w engages the blank's end over min(R, sqrt(w(D-w)))
    /// - margin. Turns engaging more than the width limit stay outside.
    /// Check machine motion on the complete program, including direction
    /// changes.
    Edge {
        /// Distance beyond stock in mm, positive and less than a radius.
        margin: f64,
    },
}

impl Pattern for ThroughWall<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let error =
            |kind, message: String| PlanError::new(ctx.op, Stage::Pattern, None, kind, message);
        let invalid = |msg: &str| error(PlanErrorKind::InvalidInput, msg.into());
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(error(
                PlanErrorKind::UnsupportedChart,
                "A through wall requires a plane chart".into(),
            ));
        };
        if ctx.region.is_some() {
            return Err(invalid("A through wall requires the entire span"));
        }
        if !self.tilt_clearance.is_finite() || self.tilt_clearance < 0. {
            return Err(invalid("Invalid tilted floor clearance"));
        }
        if ![self.stepdown, self.feed, self.link_feed, self.extension]
            .iter()
            .all(|x| x.is_finite() && *x > 0.)
        {
            return Err(invalid(
                "Through cuts need positive stepdown, feeds and end extension",
            ));
        }
        let CutterShape::Flat { diameter } = ctx.cutter.shape() else {
            return Err(invalid("A through wall requires a flat end mill"));
        };
        let radius = diameter / 2.;
        let valid = match self.floor_turns {
            FloorTurns::Outside => true,
            FloorTurns::Edge { margin } => margin > 0. && margin < radius,
        };
        if !valid {
            return Err(invalid("Invalid floor turn distance"));
        }
        let stock = ctx
            .stock
            .ok_or_else(|| invalid("Missing through-wall stock"))?;
        let point = |p| frame.apply_point(PointIn::new(p)).into_inner();
        let direction = |u| frame.apply_unit(UnitIn::new(u)).into_inner();
        let extent = |axis| {
            let span = stock
                .material_extent_in(&frame, axis)
                .map_err(|e| invalid(&e.to_string()))?
                .ok_or_else(|| {
                    error(
                        PlanErrorKind::NoMaterialRemaining,
                        "Empty through-wall stock".into(),
                    )
                })?;
            if !span.iter().all(|x| x.is_finite()) || span[0] >= span[1] {
                return Err(invalid("Invalid through-wall stock extent"));
            }
            Ok(span)
        };
        let [mut left, mut right] = extent(Unit3::X)?;
        let [_, outer] = extent(Unit3::Y)?;
        let [_, top] = extent(Unit3::Z)?;
        let no_material = || {
            error(
                PlanErrorKind::NoMaterialRemaining,
                "Stock ends outside the through-wall removal band".into(),
            )
        };
        let mut cutting_top = top;
        // A nominal layer boundary is a toolpath dimension. The next
        // flute may have to cut higher by the interface stock reserve.
        let (floor, height, mut strokes) = match self.section {
            Section::Extruded(profile, mode) => {
                if profile.first().is_some_and(|p| top <= p.0) && super::validate(profile).is_ok() {
                    return Err(no_material());
                }
                let cuts = schedule_above_floor(
                    profile,
                    outer,
                    ctx.cutter,
                    self.limits,
                    mode,
                    self.tilt_clearance,
                )
                .map_err(|cause| {
                    if cause == Refusal::NoFloorStock
                        && outer <= profile.last().unwrap().1 + self.limits.leave_min
                    {
                        return no_material();
                    }
                    refusal(ctx, cause)
                })?;
                (
                    profile[0].0,
                    profile.last().unwrap().0,
                    cuts.into_iter().map(Stroke::from).collect(),
                )
            }
            Section::Layer {
                profile,
                top_mode,
                division,
                lower,
                shank_diameter,
                upper_leave,
                interface_stock,
                operations,
            } => {
                let protected = upper_leave + stock.sampling_error();
                if !upper_leave.is_finite() || upper_leave < self.limits.leave_max {
                    return Err(invalid(
                        "The upper stock reserve must cover the planned leave",
                    ));
                }
                let layers = schedule_layers(
                    profile,
                    outer,
                    ctx.cutter,
                    self.limits,
                    top_mode,
                    Layering {
                        division,
                        stepdown: self.stepdown,
                        tilt_clearance: self.tilt_clearance,
                        shank_diameter,
                        protected,
                        lower,
                    },
                )
                .map_err(|cause| refusal(ctx, cause))?;
                if operations.len() != layers.len()
                    || operations.iter().any(String::is_empty)
                    || operations
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != layers.len()
                {
                    return Err(invalid("Expected one distinct operation per wall layer"));
                }
                let index = operations
                    .iter()
                    .position(|op| op == &ctx.op.0)
                    .ok_or_else(|| invalid("Operation is not in the wall layer sequence"))?;
                let height = profile.last().unwrap().0;
                if top > height {
                    return Err(invalid("Stock extends above the through-wall section"));
                }
                let floor = layers[index][0].z;
                if top <= floor {
                    return Err(no_material());
                }
                if !interface_stock.is_finite()
                    || interface_stock < 0.
                    || layers
                        .iter()
                        .scan(height, |roof, layer| {
                            let depth = *roof - layer[0].z;
                            *roof = layer[0].z;
                            Some(depth)
                        })
                        .any(|depth| interface_stock >= depth)
                {
                    return Err(invalid("Invalid axial stock at layer interface"));
                }
                if index > 0 {
                    let prior = stock.last_commit().filter(|record| {
                        record.op.0 == operations[index - 1]
                            && record.move_count > 0
                            && record.collisions.is_empty()
                    });
                    if prior.is_none() {
                        return Err(invalid("Missing successful preceding wall layer"));
                    }
                    let roof = layers[index - 1][0].z;
                    cutting_top = top.min(roof + interface_stock.min(stock.sampling_error()));
                    if top > cutting_top
                        && !upper_cleared(
                            ctx,
                            profile,
                            protected,
                            Point3::new(left, super::at(profile, top) + protected, cutting_top),
                            Point3::new(right, outer, top),
                            point,
                        )?
                    {
                        return Err(invalid(
                            "Remaining stock above the requested layer could not be excluded",
                        ));
                    }
                }
                let cuts = layers.into_iter().nth(index).unwrap();
                (floor, height, cuts.into_iter().map(Stroke::from).collect())
            }
            Section::Ruled(wall, mode) => {
                let [first, .., last] = wall.stations else {
                    return Err(refusal(ctx, Refusal::Profile));
                };
                // The supplied wall may extend beyond a partly cut blank.
                // Keep the full requested traversal and its end settings.
                let scale = left
                    .abs()
                    .max(right.abs())
                    .max(first.0.abs())
                    .max(last.0.abs())
                    .max(1.);
                let rounding = 32. * f64::EPSILON * scale;
                if first.0 - left > rounding || right - last.0 > rounding {
                    return Err(invalid("Draft stations must span the projected stock"));
                }
                left = left.min(first.0);
                right = right.max(last.0);
                let contact = ctx
                    .tolerance
                    .share(chipwise_geom::tolerance::ToleranceStage::Contact);
                let strokes = wall
                    .plan_above_floor(
                        outer,
                        ctx.cutter,
                        self.limits,
                        mode,
                        contact,
                        self.tilt_clearance,
                    )
                    .map_err(|cause| {
                        if cause == Refusal::NoFloorStock
                            && wall.stations.iter().all(|p| {
                                p.1 >= 0.
                                    && outer
                                        <= wall.foot.1 - (wall.top - wall.foot.0) * p.1
                                            + self.limits.leave_min
                            })
                        {
                            return no_material();
                        }
                        refusal(ctx, cause)
                    })?;
                if top <= wall.foot.0 {
                    return Err(no_material());
                }
                (wall.foot.0, wall.top, strokes)
            }
        };
        // schedule_layers already checks each nominal interval, allowing
        // for roundoff when subtracting translated chart heights.
        if !matches!(self.section, Section::Layer { .. }) && top - floor > self.stepdown {
            return Err(invalid("Through-wall stock exceeds the requested stepdown"));
        }
        if top > height {
            return Err(invalid("Stock extends above the through-wall section"));
        }
        let mut ends = [
            left - radius - self.extension,
            right + radius + self.extension,
        ];
        if left - ends[0] <= radius || ends[1] - right <= radius {
            return Err(error(
                PlanErrorKind::ToleranceNotAchievable,
                "Cannot resolve through-wall extension".into(),
            ));
        }
        let mut samples = Vec::with_capacity(strokes.len() * 2);
        let mut edge_start = None;
        for index in 0..strokes.len() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let (stroke, rest) = strokes[index..].split_first_mut().unwrap();
            let cut = stroke.start;
            if index % 2 != 0 {
                stroke.path.reverse()
            }
            let first = stroke.path.first().map_or(cut, |p| p.1);
            let last = stroke.path.last().map_or(cut, |p| p.1);
            let travel = index != 0 && edge_start.is_none();
            let start = edge_start.take().unwrap_or(ends[0]);
            // The same coordinate ends the current stroke and starts
            // the next. Only shorten an inward step along the flat floor.
            // All entries, exits and changes of axis stay fully outside.
            if let FloorTurns::Edge { margin } = self.floor_turns
                && let Some(next) = rest.first()
                && [&*stroke, next]
                    .iter()
                    .all(|s| s.path.is_empty() && s.start.slope == 0. && s.start.z == floor)
            {
                // The turn cuts the blank's end only in columns within
                // sqrt(w(D-w)) of the axis, where the disc advances past
                // the previous stroke. Beyond the margin, that span is
                // the turn's radial engagement.
                let width = cut.y - next.start.y;
                let x = if index % 2 == 0 {
                    right + margin
                } else {
                    left - margin
                };
                let reach = (width * (diameter - width)).sqrt().min(radius);
                if width > 0.
                    && width <= radius
                    && reach - margin <= self.limits.width
                    && (x > right || x < left)
                {
                    edge_start = Some(x);
                }
            }
            let end = edge_start.unwrap_or(ends[1]);
            let points = std::iter::once((start, first))
                .chain(stroke.path.iter().copied())
                .chain(std::iter::once((end, last)));
            for (i, (x, cut)) in points.enumerate() {
                let norm = chipwise_trig::hypot(cut.slope, 1.);
                if (cutting_top - cut.z) * norm > ctx.cutter.flute_length() {
                    return Err(error(
                        PlanErrorKind::InsufficientFluteLength,
                        Refusal::Flute.to_string(),
                    ));
                }
                let local = Unit3::new(Point3::new(0., cut.slope, 1.))
                    .ok_or_else(|| invalid("Invalid flank axis"))?;
                let axis = direction(local);

                let tip = point(Point3::new(
                    x,
                    cut.y + radius / norm,
                    cut.z - cut.slope * radius / norm,
                ));
                if !tip.is_finite() {
                    return Err(invalid("Through-wall pose is out of range"));
                }
                let link = i == 0 && travel;
                samples.push(PoseSample {
                    tip,
                    axis,
                    kind: if link { MoveKind::Link } else { MoveKind::Cut },
                    feed: Feed::PerMinute(if link { self.link_feed } else { self.feed }),
                    tag: Default::default(),
                    contact: None,
                });
            }
            ends.reverse();
        }
        let mut info = PassInfo::cut(0, strokes[0].start.z);
        info.prepared_entry = true;
        Ok(vec![Pass::Poses { info, samples }])
    }
}

// Cover the volume outside the permitted upper wall with boxes.
// The section recedes as Z rises. Its smallest Y on a slab occurs at
// the top, so each box encloses the complete region of interest. Only
// StockView can establish that a box is empty. A large or oblique box
// may be inconclusive even though all its subdivisions can be proved.
fn upper_cleared(
    ctx: &PatternCtx<'_>,
    profile: &[(f64, f64)],
    protected: f64,
    lo: Point3,
    hi: Point3,
    point: impl Fn(Point3) -> Point3,
) -> Result<bool, PlanError> {
    use chipwise_stockview::Region;
    let Some(stock) = ctx.stock else {
        return Ok(false);
    };
    let mut pending = vec![(lo, hi)];
    let mut budget = 10000usize;
    while let Some((mut a, b)) = pending.pop() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        a.y = a.y.max(super::at(profile, b.z) + protected);
        if a.y >= b.y {
            continue;
        }
        if budget == 0 {
            return Err(refusal(ctx, Refusal::Resolution));
        }
        budget -= 1;
        let mut min = Point3::splat(f64::INFINITY);
        let mut max = -min;
        for x in [a.x, b.x] {
            for y in [a.y, b.y] {
                for z in [a.z, b.z] {
                    let p = point(Point3::new(x, y, z));
                    if !p.is_finite() {
                        return Ok(false);
                    }
                    min = min.min(p);
                    max = max.max(p);
                }
            }
        }
        let bounds = chipwise_geom::Aabb3 { min, max };
        if stock.proves_clear(&Region::Box(bounds), 0.) {
            continue;
        }
        let size = b - a;
        let axis = size.max_position();
        let mid = a[axis] + size[axis] * 0.5;
        if !(a[axis] < mid && mid < b[axis]) || size[axis] <= stock.sampling_error() * 0.25 {
            return Ok(false);
        }
        let mut left = b;
        let mut right = a;
        left[axis] = mid;
        right[axis] = mid;
        pending.push((right, b));
        pending.push((a, left));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
    use chipwise_cutter::Cutter;
    use chipwise_geom::{Aabb3, Rigid, tolerance::ToleranceBudget};
    use chipwise_stockview::{AnalyticStock, StockBlank};
    use chipwise_toolpath::OpId;

    #[test]
    fn translated_side_wall_uses_stock_projections_and_rotates_the_whole_pose() {
        // Chart X points down in the part, Y right and Z backwards.
        let frame = Rigid::from_axes(Point3::new(12., -35., 50.), -Unit3::Z, Unit3::X, 0.).unwrap();
        let chart = PlaneChart::new(frame);
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(8., -41., 37.),
                max: Point3::new(22., -33., 57.),
            }),
            0.01,
        )
        .unwrap();
        let tool = Cutter::new(CutterShape::Flat { diameter: 6. }, 12.).unwrap();
        let cancel = CancellationToken::default();
        let ctx = PatternCtx {
            op: &OpId("side".into()),
            chart: &chart,
            region: None,
            cutter: &tool,
            tolerance: &ToleranceBudget::new(0.1, [0.01; 5]).unwrap(),
            stock: Some(&stock),
            depth: 0.,
            cancellation: &cancel,
        };
        let pattern = ThroughWall {
            floor_turns: FloorTurns::Outside,
            section: Section::Extruded(&[(0., 8.6), (6., 7.4)], Mode::SingleTilt),
            limits: Limits {
                leave_min: 0.225,
                leave_max: 0.31,
                width: 1.2,
            },
            stepdown: 6.,
            tilt_clearance: 0.,
            feed: 510.,
            link_feed: 340.,
            extension: 1.,
        };
        let first_layer = |ids: &[String], interface_stock| {
            ThroughWall {
                section: Section::Layer {
                    profile: &[(0., 8.6), (6., 7.4)],
                    division: Division::Equal,
                    top_mode: Mode::Supports,
                    lower: LowerLayers::Upright,
                    shank_diameter: 6.,
                    upper_leave: 0.35,
                    interface_stock,
                    operations: ids,
                },
                stepdown: 3.,
                ..pattern
            }
            .generate(&ctx)
        };
        let ids = ["side".to_owned(), "base".to_owned()];
        assert!(first_layer(&ids, 0.).is_ok());
        for stock in [-0.01, f64::NAN, 3.] {
            assert!(first_layer(&ids, stock).is_err());
        }
        for bad in [["side", "side"], ["side", ""], ["top", "base"]] {
            assert!(first_layer(&bad.map(str::to_owned), 0.).is_err());
        }
        assert!(first_layer(&ids[..1], 0.).is_err());

        let passes = pattern.generate(&ctx).unwrap();
        let [Pass::Poses { info, samples }] = &passes[..] else {
            panic!()
        };
        assert!(info.prepared_entry);
        assert_eq!(samples.len(), 4);
        let norm = 1.04_f64.sqrt();
        let first = Point3::new(23.825, -35., 61.);
        let raised = Point3::new(20.825 + 3. / norm, -35. - 0.6 / norm, 33.);
        let expected = [
            first,
            first - Point3::Z * 28.,
            raised,
            raised + Point3::Z * 28.,
        ];
        for (i, (s, tip)) in samples.iter().zip(expected).enumerate() {
            let axis = if i < 2 {
                -Point3::Y
            } else {
                Point3::new(-0.2, -1., 0.) / norm
            };
            assert!(s.axis.get().distance(axis) < 1e-10);
            assert!(s.tip.distance(tip) < 1e-10);
            assert_eq!(
                s.kind,
                if i == 2 {
                    MoveKind::Link
                } else {
                    MoveKind::Cut
                }
            );
            assert_eq!(s.feed, Feed::PerMinute(if i == 2 { 340. } else { 510. }));
        }
        assert!(
            ThroughWall {
                stepdown: 5.99,
                ..pattern
            }
            .generate(&ctx)
            .is_err()
        );
        let short = Cutter::new(CutterShape::Flat { diameter: 6. }, 5.99).unwrap();
        assert_eq!(
            pattern
                .generate(&PatternCtx {
                    cutter: &short,
                    ..ctx
                })
                .unwrap_err()
                .kind,
            PlanErrorKind::InsufficientFluteLength
        );
        assert!(
            pattern
                .generate(&PatternCtx { stock: None, ..ctx })
                .is_err()
        );
        assert!(
            ThroughWall {
                section: Section::Extruded(&[(0., 8.6), (5.5, 7.4)], Mode::SingleTilt),
                ..pattern
            }
            .generate(&ctx)
            .is_err()
        );
        assert!(
            ThroughWall {
                extension: 0.,
                ..pattern
            }
            .generate(&ctx)
            .is_err()
        );
        let reduced = |x| {
            AnalyticStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::new(8., -41., 37.),
                    max: Point3::new(x, -33., 57.),
                }),
                0.01,
            )
            .unwrap()
        };
        for (x, expected) in [
            (20.8, PlanErrorKind::InvalidInput),
            (19.6, PlanErrorKind::NoMaterialRemaining),
        ] {
            assert_eq!(
                pattern
                    .generate(&PatternCtx {
                        stock: Some(&reduced(x)),
                        ..ctx
                    })
                    .unwrap_err()
                    .kind,
                expected
            );
        }
        // Same tilted chart, now with a varying draft along local X.
        let wall = RuledWall {
            foot: (0., 8.6),
            top: 6.,
            stations: &[(-7., 0.04), (13., 0.20)],
        };
        let ruled = ThroughWall {
            section: Section::Ruled(wall, RuledMode::Fixed),
            tilt_clearance: 0.01,
            ..pattern
        };
        let passes = ruled.generate(&ctx).unwrap();
        let [Pass::Poses { samples, .. }] = &passes[..] else {
            panic!()
        };
        let groups: Vec<_> = samples.chunk_by(|a, b| a.axis == b.axis).collect();
        let slopes = wall
            .index_slopes(
                10.,
                &tool,
                pattern.limits,
                RuledMode::Fixed,
                ruled.tilt_clearance,
            )
            .unwrap();
        assert_ne!(
            slopes,
            wall.index_slopes(10., &tool, pattern.limits, RuledMode::Fixed, 0.)
                .unwrap()
        );
        assert_eq!(groups.len(), slopes.len());
        for (i, (group, m)) in groups.iter().zip(slopes).enumerate() {
            let expected = Point3::new(m, -1., 0.) / chipwise_trig::hypot(m, 1.);
            assert!(group[0].axis.get().distance(expected) < 1e-10);
            assert_eq!(
                group[0].kind,
                if i == 0 {
                    MoveKind::Cut
                } else {
                    MoveKind::Link
                }
            );
            assert!(group[1..].iter().all(|p| p.kind == MoveKind::Cut));
            let (from, to) = if i % 2 == 0 { (61., 33.) } else { (33., 61.) };
            assert_eq!(group[0].tip.z, from);
            assert_eq!(group.last().unwrap().tip.z, to);
        }
        // The flank returns along negative chart X. Both its axis and
        // Y offset must start at the high draft, including the overrun.
        let follow = ThroughWall {
            section: Section::Ruled(
                wall,
                RuledMode::Follow {
                    chord: 0.0003,
                    split: super::super::WidthSplit::Parallel,
                },
            ),
            ..pattern
        };
        let passes = follow.generate(&ctx).unwrap();
        let [Pass::Poses { samples, .. }] = &passes[..] else {
            panic!()
        };
        let flank = &samples[2..];
        assert_eq!(flank[0].kind, MoveKind::Link);
        assert!(flank[1..].iter().all(|s| s.kind == MoveKind::Cut));
        for point in flank {
            let x = (50. - point.tip.z).clamp(-7., 13.);
            let q = 0.04 + 0.16 * (x + 7.) / 20.;
            let n = chipwise_trig::hypot(q, 1.);
            assert!(point.axis.get().distance(Point3::new(-q, -1., 0.) / n) < 1e-10);
            assert!((point.tip.y + 35. + 3. * q / n).abs() < 1e-10);
            let reserve = 3. * ((1. + 0.048_f64.powi(2)).sqrt() - 1.);
            assert!((point.tip.x - 12. - 8.825 - reserve - 3. / n).abs() < 1e-10);
        }
        let longer = RuledWall {
            stations: &[(-7.5, 0.04), (14., 0.20)],
            ..wall
        };
        let extended = ThroughWall {
            section: Section::Ruled(longer, RuledMode::Fixed),
            ..pattern
        }
        .generate(&ctx)
        .unwrap();
        let [Pass::Poses { samples, .. }] = &extended[..] else {
            panic!()
        };
        assert_eq!(samples[0].tip.z, 61.5);
        assert_eq!(samples[1].tip.z, 32.);
        let truncated = RuledWall {
            stations: &[(-6., 0.04), (13., 0.20)],
            ..wall
        };
        assert!(
            ThroughWall {
                section: Section::Ruled(truncated, RuledMode::Fixed),
                ..pattern
            }
            .generate(&ctx)
            .is_err()
        );
        cancel.cancel();
        assert!(pattern.generate(&ctx).is_err());
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod turn_tests;

//! The prepared stream of moves the judge has accepted, and the stock the
//! operation reports left.

use chipwise_cam::engine::{AdaptiveGap, OperationFrame};
use chipwise_camcore::{
    link::{PreparedIntent, PreparedLeg, PreparedSource, PreparedStream, PreparedTurn},
    pattern::PreparedJudge,
    pipeline::{LinkRefusal, MoveFeeds, OmissionTrace, OmittedCut, PlanError},
};
use chipwise_geom::{Aabb2, Point3, PointIn, Unit3};
use chipwise_stockview::CuttingBand;
use chipwise_toolpath::{Feed, MoveKind as Kind, OpId, ToolId};

use crate::section::{LevelGap, MoveKind, PathPoint, Polylines, PostedModel};

/// The portion of a flat flute above the allowed axial cut must be in air.
pub(super) struct AxialLimit {
    pub(super) stepdown: f64,
    pub(super) radius: f64,
    pub(super) flute: f64,
    pub(super) tolerance: f64,
}

impl AxialLimit {
    fn permits(&self, judge: &dyn PreparedJudge, axis: Unit3, leg: &PreparedLeg) -> bool {
        if leg.intent != PreparedIntent::Remove {
            return true;
        }
        let (from, to, extra) = envelope(leg);
        self.clear_above(judge.stock(), axis, from, to, extra)
    }

    /// With zero stepdown this asks whether the entire cutting sweep is in air.
    fn clear_above(
        &self,
        stock: &dyn chipwise_stockview::StockView,
        axis: Unit3,
        from: Point3,
        to: Point3,
        extra: f64,
    ) -> bool {
        if self.flute <= self.stepdown {
            // No part of a valid flute extends above the allowed depth.
            return from.is_finite()
                && to.is_finite()
                && self.stepdown.is_finite()
                && self.flute.is_finite()
                && self.flute > 0.0
                && self.radius.is_finite()
                && self.radius > 0.0
                && self.tolerance.is_finite()
                && self.tolerance > 0.0;
        }
        CuttingBand {
            from,
            to,
            axis,
            radius_mm: self.radius + extra,
            low_mm: self.stepdown,
            high_mm: self.flute,
        }
        .clear_at_stock_resolution(stock, self.tolerance)
    }
}

struct Branch {
    axial_limit: Option<AxialLimit>,
    offer_ends: Vec<usize>,
}

pub(super) struct Schedule {
    pub(super) stream: PreparedStream,
    pub(super) gaps: Vec<AdaptiveGap>,
    pub(super) blocked: Vec<PlanError>,
    /// Running chord id for motion offered to the judge.
    chord: u32,
    branch: Option<Branch>,
}

impl Schedule {
    pub(super) fn new(op: OpId, tool: ToolId, axis: Unit3) -> Self {
        Self {
            stream: PreparedStream {
                op,
                tool,
                axis,
                legs: Vec::new(),
            },
            gaps: Vec::new(),
            blocked: Vec::new(),
            chord: 0,
            branch: None,
        }
    }

    pub(super) fn branch(&self, axial_limit: Option<AxialLimit>) -> Self {
        let mut branch = Self::new(
            self.stream.op.clone(),
            self.stream.tool.clone(),
            self.stream.axis,
        );
        branch.chord = self.chord;
        branch.branch = Some(Branch {
            axial_limit,
            offer_ends: Vec::new(),
        });
        branch
    }

    pub(super) fn take_branch(&mut self, branch: Self) {
        if let (Some(parent), Some(child)) = (&mut self.branch, branch.branch) {
            let offset = self.stream.legs.len();
            parent
                .offer_ends
                .extend(child.offer_ends.into_iter().map(|end| offset + end));
        }
        self.stream.legs.extend(branch.stream.legs);
        self.gaps.extend(branch.gaps);
        self.blocked.extend(branch.blocked);
        self.chord = branch.chord;
    }

    pub(super) fn repeat_offers(&self, judge: &mut dyn PreparedJudge) -> bool {
        let Some(branch) = &self.branch else {
            return false;
        };
        let mut start = 0;
        for &end in &branch.offer_ends {
            if judge
                .offer(self.stream.axis, &self.stream.legs[start..end])
                .is_err()
            {
                return false;
            }
            start = end;
        }
        start == self.stream.legs.len()
    }

    /// Bound stock above the proposed axial limit by subtracting only
    /// accepted sweeps that clear the entire upper band. The stock view's
    /// sampled footprint can miss a sliver beside a prior cutter path.
    pub(super) fn upper_stock(
        &self,
        frame: &OperationFrame,
        bounds: chipwise_geom::Aabb3,
        band: std::ops::Range<f64>,
        radius: f64,
        flute: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Polylines, String> {
        let inverse = frame.frame.inverse();
        let chart = |p| inverse.apply_point(PointIn::new(p)).into_inner();
        let mut clip = Aabb2::empty();
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    clip.include_point(chart(Point3::new(x, y, z)).truncate());
                }
            }
        }
        // Account for output rounding before using an earlier cutter path
        // as known empty volume.
        let reserve = crate::tolerance::POSTED_TOLERANCE_MM;
        let chords = self.stream.legs.iter().filter_map(|leg| {
            if radius <= reserve || leg.intent != PreparedIntent::Remove || leg.turn.is_some() {
                return None;
            }
            let from = chart(leg.from);
            let to = chart(leg.to);
            (from.z.max(to.z) <= band.start - reserve
                && from.z.min(to.z) + flute >= band.end + reserve)
                .then_some([from.truncate().to_array(), to.truncate().to_array()])
        });
        crate::level::uncut_upper_stock(clip, chords, radius - reserve, cancelled)
    }

    /// A reordered removal must stay inside the pocket envelope. The
    /// ordinary continuation can then use its own rules on disjoint sweeps.
    pub(super) fn removal_confined(
        &self,
        frame: &OperationFrame,
        bounds: Aabb2,
        reserve: f64,
    ) -> bool {
        self.stream
            .legs
            .iter()
            .filter(|leg| leg.intent == PreparedIntent::Remove)
            .all(|leg| {
                let sweep = sweep_bounds(leg, frame, reserve);
                bounds.contains_point(sweep.min) && bounds.contains_point(sweep.max)
            })
    }

    /// The slab comparison is cropped to the pocket. Elsewhere, the same
    /// removing sweeps must occur.
    pub(super) fn same_removal_outside(
        &self,
        other: &Self,
        frame: &OperationFrame,
        bounds: Aabb2,
        reserve: f64,
    ) -> bool {
        let outside = |leg: &&PreparedLeg| {
            if leg.intent != PreparedIntent::Remove {
                return false;
            }
            let sweep = sweep_bounds(leg, frame, reserve);
            !bounds.contains_point(sweep.min) || !bounds.contains_point(sweep.max)
        };
        let geometry = |leg: &PreparedLeg| (leg.from, leg.to, leg.turn);
        self.stream
            .legs
            .iter()
            .filter(outside)
            .map(geometry)
            .eq(other.stream.legs.iter().filter(outside).map(geometry))
    }

    /// Full prepared leg traversal at commanded rates, before controller
    /// blending. Any motion the offer coalesced is counted once.
    pub(super) fn seconds(&self, rapid: f64) -> f64 {
        self.stream
            .legs
            .iter()
            .map(|leg| {
                let rate = match leg.feed {
                    Feed::Rapid => rapid,
                    Feed::PerMinute(rate) => rate,
                    Feed::PerRevolution(_) => return f64::INFINITY,
                };
                60.0 * leg.curve().length() / rate
            })
            .sum()
    }

    /// Offers `path`, which continues from `from`, to the judge. Accepted
    /// motion joins the stream. On refusal the index of the first refused
    /// point comes back and the stream is unchanged.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn offer(
        &mut self,
        judge: &mut dyn PreparedJudge,
        from: Option<PathPoint>,
        path: &[PathPoint],
        level: usize,
        pass: usize,
        frame: &OperationFrame,
        model: PostedModel,
        axial_scope: Option<Aabb2>,
    ) -> Result<(), usize> {
        self.attempt(judge, from, path, level, pass, frame, model, axial_scope)
            .map_err(|failure| failure.point)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn attempt(
        &mut self,
        judge: &mut dyn PreparedJudge,
        from: Option<PathPoint>,
        path: &[PathPoint],
        level: usize,
        pass: usize,
        frame: &OperationFrame,
        model: PostedModel,
        axial_scope: Option<Aabb2>,
    ) -> Result<(), super::drive::Declined> {
        let start = self.stream.legs.len();
        let chord = self.chord;
        let mut ends = Vec::with_capacity(path.len());
        let mut previous = from;
        for (index, &point) in path.iter().enumerate() {
            if let Some(previous) = previous {
                let before = self.stream.legs.len();
                self.push(
                    previous,
                    point,
                    frame,
                    model,
                    PreparedSource {
                        level: level as u32,
                        pass: pass as u32,
                        chord: self.chord,
                    },
                );
                if self.stream.legs.len() > before {
                    ends.push(index);
                    self.chord = self.chord.wrapping_add(1);
                } else {
                    // Too short to be a move: the next one starts from the
                    // same place.
                    continue;
                }
            }
            previous = Some(point);
        }
        let legs = self.stream.legs.split_off(start);
        let axial_limit = self
            .branch
            .as_ref()
            .and_then(|branch| branch.axial_limit.as_ref());
        if let Some(leg) = legs.iter().position(|leg| {
            axial_limit.is_some_and(|limit| {
                // Ordinary lower levels use their usual checks for sweeps
                // wholly outside the taper. Compare additionally matches
                // exterior sweeps against its level-first reference.
                let outside = axial_scope.is_some_and(|scope| {
                    !sweep_bounds(
                        leg,
                        frame,
                        limit.radius + limit.tolerance + judge.stock().sampling_error(),
                    )
                    .intersects(&scope)
                });
                !outside && !limit.permits(judge, self.stream.axis, leg)
            })
        }) {
            self.chord = chord;
            return Err(ends[leg].into());
        }
        let result = judge.offer(self.stream.axis, &legs);
        match result {
            Ok(()) => {
                self.stream.legs.extend(legs);
                if let Some(branch) = &mut self.branch {
                    branch.offer_ends.push(self.stream.legs.len());
                }
                Ok(())
            }
            Err(refusal) => {
                self.chord = chord;
                if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
                    eprintln!(
                        "judge refused level={level} pass={pass} leg={} of {}: {}",
                        refusal.leg,
                        legs.len(),
                        refusal.error
                    );
                }
                let stock = matches!(
                    refusal.error.link_refusal,
                    Some(LinkRefusal::StockMotion { .. })
                )
                .then(|| {
                    let mut error = refusal.error;
                    let mut skipped = OmittedCut::piece(&error);
                    // This rejected offer has no source span in the program.
                    // Keep its own part-frame trace for the omitted cut.
                    let tips: Vec<_> = legs
                        .iter()
                        .filter(|p| p.intent == PreparedIntent::Remove)
                        .take(24)
                        .flat_map(|p| [p.from.to_array(), p.to.to_array()])
                        .collect();
                    if !tips.is_empty() {
                        skipped.traces.push(OmissionTrace {
                            code: skipped.finding.code.clone(),
                            tips,
                        });
                    }
                    error.omitted = Some(Box::new(skipped));
                    Box::new(error)
                });
                Err(super::drive::Declined {
                    point: ends.get(refusal.leg).copied().unwrap_or(0),
                    stock,
                })
            }
        }
    }

    pub(super) fn add_gaps(
        &mut self,
        frame: &OperationFrame,
        gaps: impl Iterator<Item = LevelGap>,
    ) {
        self.gaps.extend(gaps.map(|gap| {
            AdaptiveGap {
                reason: gap.reason,
                area_mm2: gap.area_mm2,
                level_depth_mm: gap.depth,
                bore: None,
                rings: gap
                    .rings
                    .into_iter()
                    .map(|ring| {
                        ring.into_iter()
                            .map(|[x, y]| {
                                frame
                                    .frame
                                    .apply_point(PointIn::new(Point3::new(x, y, gap.depth)))
                                    .into_inner()
                                    .to_array()
                            })
                            .collect()
                    })
                    .collect(),
            }
        }));
    }

    fn push(
        &mut self,
        from: PathPoint,
        to: PathPoint,
        frame: &OperationFrame,
        model: PostedModel,
        source: PreparedSource,
    ) {
        let Some((a, b)) = segment(frame, from, to) else {
            return;
        };
        let (kind, feed, mut intent) = motion(model.feeds, to.kind);
        if to.kind == MoveKind::Retract
            && from.xy() == to.xy()
            && to.z_chart_depth > from.z_chart_depth
            && to.centre.is_none()
            && self
                .stream
                .axis
                .get()
                .to_array()
                .into_iter()
                .filter(|&v| v != 0.)
                .count()
                > 1
        {
            intent = PreparedIntent::AxialRise;
        }
        self.stream.legs.push(PreparedLeg {
            from: a,
            to: b,
            turn: to.centre.map(|[x, y]| PreparedTurn {
                center: frame
                    .frame
                    .apply_point(PointIn::new(Point3::new(x, y, from.z_chart_depth)))
                    .into_inner(),
                normal: frame.axis,
                turns: 0,
            }),
            kind,
            feed,
            intent,
            source,
        });
    }
}

/// Timing and the prepared stream use the same endpoints and feed modes.
pub(super) fn segment(
    frame: &OperationFrame,
    from: PathPoint,
    to: PathPoint,
) -> Option<(Point3, Point3)> {
    let position = |p: PathPoint| {
        frame
            .frame
            .apply_point(PointIn::new(Point3::new(p.x, p.y, p.z_chart_depth)))
            .into_inner()
    };
    let (a, b) = (position(from), position(to));
    // Heights that agree to rounding give a move too short to be one.
    if a.distance(b) <= MIN_LEG_MM {
        return None;
    }
    Some((a, b))
}

/// Price and publish by the proposed leg's role in the cutting chart.
/// Several roles share a published Link. Only a stay-down return can use
/// the no-engagement rate. The judge must accept every travel leg against
/// the stock preceding it before any of these moves can be published.
pub(super) fn motion(feeds: MoveFeeds, role: MoveKind) -> (Kind, Feed, PreparedIntent) {
    use PreparedIntent::{Remove, Travel};
    match role {
        MoveKind::Rapid => (Kind::Rapid, Feed::Rapid, Travel),
        MoveKind::Retract => (Kind::Retract, Feed::PerMinute(feeds.retract), Travel),
        MoveKind::Landing => (Kind::Plunge, Feed::PerMinute(feeds.plunge), Travel),
        MoveKind::StayDown => (Kind::Link, Feed::PerMinute(feeds.link), Travel),
        MoveKind::Crossing | MoveKind::Descent => (Kind::Link, Feed::PerMinute(feeds.cut), Travel),
        MoveKind::Cut => (Kind::Cut, Feed::PerMinute(feeds.cut), Remove),
        MoveKind::Ramp => (Kind::Ramp, Feed::PerMinute(feeds.ramp), Remove),
    }
}

/// A turn is enclosed by a disc moving along its axis, never just
/// the endpoint chord. This bound suffices for both the upper flute
/// check and the planar scope of a reordered cut.
fn envelope(leg: &PreparedLeg) -> (Point3, Point3, f64) {
    let Some(turn) = leg.turn else {
        return (leg.from, leg.to, 0.);
    };
    let axis = turn.normal.get();
    let end = turn.center + axis * (leg.to - leg.from).dot(axis);
    (
        turn.center,
        end,
        leg.from.distance(turn.center).max(leg.to.distance(end)),
    )
}

fn sweep_bounds(leg: &PreparedLeg, frame: &OperationFrame, reserve: f64) -> Aabb2 {
    let inverse = frame.frame.inverse();
    let chart = |point| {
        inverse
            .apply_point(PointIn::new(point))
            .into_inner()
            .truncate()
    };
    let (a, b, extra) = envelope(leg);
    Aabb2::from_points([chart(a), chart(b)]).expanded(reserve + extra)
}

/// Shorter than this, two poses are one. The toolpath's own continuity
/// limit is 1e-6 mm.
const MIN_LEG_MM: f64 = 1e-5;

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Aabb3;
    use chipwise_stockview::{StockSnapshot, StockView, box_snapshot};

    struct RecordingJudge {
        stock: std::sync::Arc<dyn StockSnapshot>,
        batches: Vec<Vec<u32>>,
    }

    impl PreparedJudge for RecordingJudge {
        fn offer(
            &mut self,
            _: Unit3,
            legs: &[PreparedLeg],
        ) -> Result<(), chipwise_camcore::pattern::PreparedRefusal> {
            self.batches
                .push(legs.iter().map(|leg| leg.source.chord).collect());
            Ok(())
        }

        fn stock(&self) -> &dyn StockView {
            self.stock.as_ref()
        }
    }

    fn cutting_chord(chord: u32, height: f64) -> PreparedLeg {
        PreparedLeg {
            from: Point3::new(-1.0, 0.0, height),
            to: Point3::new(1.0, 0.0, height),
            turn: None,
            kind: Kind::Cut,
            feed: Feed::PerMinute(100.0),
            intent: PreparedIntent::Remove,
            source: PreparedSource {
                level: 0,
                pass: 0,
                chord,
            },
        }
    }

    #[test]
    fn repeating_branch_keeps_nested_offer_boundaries_and_every_leg() {
        let original = Schedule::new(OpId("taper".into()), ToolId("mill".into()), Unit3::Z);
        let mut parent = original.branch(None);
        parent.stream.legs.push(cutting_chord(0, 0.0));
        parent.branch.as_mut().unwrap().offer_ends.push(1);
        let mut child = parent.branch(None);
        child.stream.legs.extend([
            cutting_chord(1, 0.0),
            cutting_chord(2, 0.0),
            cutting_chord(3, 0.0),
        ]);
        child.branch.as_mut().unwrap().offer_ends.extend([2, 3]);
        parent.take_branch(child);
        let stock = box_snapshot(
            Aabb3 {
                min: Point3::new(-1.0, 0.0, 2.0),
                max: Point3::new(1.0, 1.0, 3.0),
            },
            0.1,
        )
        .unwrap();
        let mut judge = RecordingJudge {
            stock,
            batches: Vec::new(),
        };
        assert!(parent.repeat_offers(&mut judge));
        assert_eq!(judge.batches, [vec![0], vec![1, 2], vec![3]]);

        parent.stream.legs.push(cutting_chord(4, 0.0));
        judge.batches.clear();
        assert!(!parent.repeat_offers(&mut judge), "trailing unrecorded cut");
        parent.branch.as_mut().unwrap().offer_ends.push(5);
        judge.batches.clear();
        assert!(parent.repeat_offers(&mut judge));
        assert_eq!(judge.batches, [vec![0], vec![1, 2], vec![3], vec![4]]);
    }

    #[test]
    fn an_air_stroke_includes_the_full_radius_and_both_ends_of_the_flute() {
        let stock = box_snapshot(
            Aabb3 {
                min: Point3::new(-1., -1., 0.),
                max: Point3::new(1., 1., 1.),
            },
            0.025,
        )
        .unwrap();
        let cutter = AxialLimit {
            stepdown: 0.,
            radius: 0.5,
            flute: 2.,
            tolerance: 0.1,
        };
        // A thin bite, including one at either axial extremity, must
        // survive even when thinner than the query's inset.
        for (y, z, empty) in [
            (1.6, 0., true),
            (1.48, 0., false),
            (0., 0.98, false),
            (0., -1.98, false),
            (0., -2.2, true),
        ] {
            let a = Point3::new(-2., y, z);
            let b = Point3::new(2., y, z);
            assert_eq!(
                cutter.clear_above(stock.as_ref(), Unit3::Z, a, b, 0.),
                empty,
                "{y} {z}"
            );
        }
    }

    #[test]
    fn axial_limit_checks_a_band_thinner_than_the_sweep_tolerance() {
        let stock = box_snapshot(
            Aabb3 {
                min: Point3::new(-1.0, -0.4, 3.02),
                max: Point3::new(1.0, 0.4, 3.08),
            },
            0.025,
        )
        .unwrap();
        let judge = RecordingJudge {
            stock,
            batches: Vec::new(),
        };
        let limit = AxialLimit {
            stepdown: 3.0,
            radius: 0.5,
            flute: 3.15,
            tolerance: 0.1,
        };
        assert!(!limit.permits(&judge, Unit3::Z, &cutting_chord(0, 0.0)));
        assert!(limit.permits(&judge, Unit3::Z, &cutting_chord(0, 0.3)));
    }

    #[test]
    fn an_upper_flute_or_scope_check_includes_the_bulge_of_a_turn() {
        let stock = box_snapshot(
            Aabb3 {
                min: Point3::new(-0.3, -1.2, 3.1),
                max: Point3::new(0.3, -0.9, 3.5),
            },
            0.025,
        )
        .unwrap();
        let judge = RecordingJudge {
            stock,
            batches: vec![],
        };
        let limit = AxialLimit {
            stepdown: 3.,
            radius: 0.25,
            flute: 4.,
            tolerance: 0.1,
        };
        let mut leg = cutting_chord(0, 0.);
        let frame = OperationFrame {
            frame: chipwise_stockview::PlaneFrame::from_axes(
                Point3::ZERO,
                Unit3::X,
                Unit3::Y,
                1e-8,
            )
            .unwrap(),
            axis: Unit3::Z,
        };
        let witness = chipwise_geom::Point2::new(0., -1.);
        assert!(limit.permits(&judge, Unit3::Z, &leg));
        assert!(!sweep_bounds(&leg, &frame, limit.radius).contains_point(witness));
        leg.turn = Some(PreparedTurn {
            center: Point3::ZERO,
            normal: Unit3::Z,
            turns: 0,
        });
        assert!(!limit.permits(&judge, Unit3::Z, &leg));
        assert!(sweep_bounds(&leg, &frame, limit.radius).contains_point(witness));
    }

    #[test]
    fn a_scheduled_ramp_is_a_helix_and_level_lap_about_the_chart_normal() {
        let frame = OperationFrame {
            frame: chipwise_stockview::PlaneFrame::from_axes(
                Point3::new(12., 1., -4.),
                Unit3::Y,
                Unit3::Z,
                1e-8,
            )
            .unwrap(),
            axis: Unit3::X,
        };
        let mut schedule = Schedule::new(OpId("bore".into()), ToolId("mill".into()), frame.axis);
        let model = PostedModel {
            feeds: MoveFeeds {
                cut: 1000.,
                lead: 1000.,
                plunge: 300.,
                ramp: 425.,
                link: 1700.,
                retract: 1000.,
                rapid: None,
            },
            flute_length_mm: 12.,
            blank_max: [10.; 3],
        };
        let at = |x, z_chart_depth| PathPoint {
            x,
            y: 4.,
            z_chart_depth,
            kind: MoveKind::Ramp,
            centre: Some([2., 4.]),
        };
        let path = [at(3., 1.), at(1., 0.9), at(3., 0.9), at(1., 0.9)];
        for (chord, ab) in path.windows(2).enumerate() {
            schedule.push(
                ab[0],
                ab[1],
                &frame,
                model,
                PreparedSource {
                    level: 0,
                    pass: 0,
                    chord: chord as u32,
                },
            );
        }
        let legs = &schedule.stream.legs;
        assert_eq!(legs.len(), 3);
        for leg in legs {
            assert_eq!(leg.feed, Feed::PerMinute(425.));
            assert_eq!(leg.kind, Kind::Ramp);
            assert_eq!(leg.intent, PreparedIntent::Remove);
            let turn = leg.turn.unwrap();
            assert_eq!(turn.normal, Unit3::X);
            assert_eq!(turn.center, Point3::new(leg.from.x, 3., 0.));
        }
        assert!(matches!(
            legs[0].curve(),
            chipwise_geom::Curve3::Helix { .. }
        ));
        assert!(
            legs[1..]
                .iter()
                .all(|leg| matches!(leg.curve(), chipwise_geom::Curve3::Arc { .. }))
        );
        assert_eq!(legs[0].to, legs[2].to);
        let pi = std::f64::consts::PI;
        let length = chipwise_trig::hypot(pi, 0.1) + 2. * pi;
        assert!((schedule.seconds(3000.) - length * 60. / 425.).abs() < 1e-9);
    }
}

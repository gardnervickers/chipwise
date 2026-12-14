//! The prepared stream of moves the judge has accepted, and the stock the
//! operation reports left.

use chipwise_cam::engine::{AdaptiveGap, OperationFrame};
use chipwise_camcore::{
    link::{PreparedIntent, PreparedLeg, PreparedSource, PreparedStream},
    pattern::PreparedJudge,
};
use chipwise_geom::{Aabb2, Point3, PointIn, Unit3};
use chipwise_stockview::Region;
use chipwise_toolpath::{Feed, MoveKind as Kind, OpId, ToolId};

use crate::section::{LevelGap, MoveKind, PathPoint, PostedModel};

/// The portion of a flat flute above the allowed axial cut must be in air.
pub(super) struct AxialLimit {
    pub(super) stepdown: f64,
    pub(super) radius: f64,
    pub(super) flute: f64,
    pub(super) tolerance: f64,
}

impl AxialLimit {
    fn permits(&self, judge: &dyn PreparedJudge, axis: Unit3, leg: &PreparedLeg) -> bool {
        leg.intent != PreparedIntent::Remove
            || self.clear_above(judge.stock(), axis, leg.from, leg.to)
    }

    /// With zero stepdown this asks whether the entire cutting sweep is in air.
    pub(super) fn clear_above(
        &self,
        stock: &dyn chipwise_stockview::StockView,
        axis: Unit3,
        from: Point3,
        to: Point3,
    ) -> bool {
        if self.flute <= self.stepdown {
            return true;
        }
        // Cover the upper band even when the stock probe insets its
        // cylinder by tolerance and the band is thinner than that.
        let rounding = 64.0
            * f64::EPSILON
            * (1.0 + from.abs().max(to.abs()).max_element() + self.flute + self.radius);
        let pad = self.tolerance + rounding;
        let up = (self.stepdown - pad) * axis.get();
        let region = Region::FlatCutterSweep {
            from: from + up,
            to: to + up,
            axis,
            radius: self.radius + pad,
            flute: self.flute - self.stepdown + 2.0 * pad,
        };
        stock.proves_clear(&region, self.tolerance)
    }
}

struct Branch {
    axial_limit: Option<AxialLimit>,
    offer_ends: Vec<usize>,
}

pub(super) struct Schedule {
    pub(super) stream: PreparedStream,
    pub(super) gaps: Vec<AdaptiveGap>,
    /// Running chord id for motion offered to the judge.
    chord: u32,
    branch: Option<Branch>,
    /// Feed for level travel in air, when it is not the cutting feed.
    pub(super) travel_feed: Option<f64>,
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
            chord: 0,
            branch: None,
            travel_feed: None,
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
        branch.travel_feed = self.travel_feed;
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
                leg.turn.is_none()
                    && bounds.contains_point(sweep.min)
                    && bounds.contains_point(sweep.max)
            })
    }

    /// The slab comparison is cropped to the pocket. Elsewhere, the same
    /// removing sweeps must occur. Every prepared adapter move is linear;
    /// an analytic turn would have to be enclosed by a different bound.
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
            leg.turn.is_some()
                || !bounds.contains_point(sweep.min)
                || !bounds.contains_point(sweep.max)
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
                60.0 * leg.from.distance(leg.to) / rate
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
    ) -> Result<(), usize> {
        self.offer_checked(
            judge,
            from,
            path,
            level,
            pass,
            frame,
            model,
            None,
            |_, _| true,
        )
    }

    /// Apply another stock proof after coalescing, on the legs the audit
    /// and post actually see.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn offer_checked(
        &mut self,
        judge: &mut dyn PreparedJudge,
        from: Option<PathPoint>,
        path: &[PathPoint],
        level: usize,
        pass: usize,
        frame: &OperationFrame,
        model: PostedModel,
        axial_scope: Option<Aabb2>,
        permits: impl Fn(&dyn chipwise_stockview::StockView, &PreparedLeg) -> bool,
    ) -> Result<(), usize> {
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
            let axial_clear = axial_limit.is_none_or(|limit| {
                // Ordinary lower levels use their usual checks for sweeps
                // wholly outside the taper. Compare additionally matches
                // exterior sweeps against its level-first reference.
                let outside = axial_scope.is_some_and(|scope| {
                    leg.turn.is_none()
                        && !sweep_bounds(
                            leg,
                            frame,
                            limit.radius + limit.tolerance + judge.stock().sampling_error(),
                        )
                        .intersects(&scope)
                });
                outside || limit.permits(judge, self.stream.axis, leg)
            });
            !axial_clear || !permits(judge.stock(), leg)
        }) {
            self.chord = chord;
            return Err(ends[leg]);
        }
        match judge.offer(self.stream.axis, &legs) {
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
                Err(ends.get(refusal.leg).copied().unwrap_or(0))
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
        let (kind, feed, intent) = Feeds {
            cut: model.cut_feed_mm_min,
            entry: model.entry_feed_mm_min,
            ramp: model.ramp_feed_mm_min,
            travel: self.travel_feed.unwrap_or(model.cut_feed_mm_min),
        }
        .motion(from, to);
        self.stream.legs.push(PreparedLeg {
            from: a,
            to: b,
            turn: None,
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

#[derive(Clone, Copy)]
pub(super) struct Feeds {
    pub(super) cut: f64,
    pub(super) entry: f64,
    pub(super) ramp: f64,
    pub(super) travel: f64,
}

impl Feeds {
    pub(super) fn motion(self, from: PathPoint, to: PathPoint) -> (Kind, Feed, PreparedIntent) {
        let cut_feed = Feed::PerMinute(self.cut);
        let entry_feed = Feed::PerMinute(self.entry);
        let ramp_feed = Feed::PerMinute(self.ramp);
        match to.kind {
            MoveKind::Rapid => (Kind::Rapid, Feed::Rapid, PreparedIntent::Travel),
            MoveKind::Retract => (Kind::Retract, cut_feed, PreparedIntent::Travel),
            MoveKind::Link if uses_entry_feed(from, to) => {
                (Kind::Plunge, entry_feed, PreparedIntent::Travel)
            }
            // Travel through cleared space runs at the machine's top feed
            // when the planner knows it.
            MoveKind::Link | MoveKind::Descent => (
                Kind::Link,
                Feed::PerMinute(self.travel),
                PreparedIntent::Travel,
            ),
            MoveKind::Cut | MoveKind::WallContour => (Kind::Cut, cut_feed, PreparedIntent::Remove),
            MoveKind::Lead => (Kind::Lead, cut_feed, PreparedIntent::Remove),
            MoveKind::Plunge => (Kind::Plunge, entry_feed, PreparedIntent::Remove),
            MoveKind::Ramp => (Kind::Ramp, ramp_feed, PreparedIntent::Remove),
        }
    }
}

fn sweep_bounds(leg: &PreparedLeg, frame: &OperationFrame, reserve: f64) -> Aabb2 {
    let inverse = frame.frame.inverse();
    let chart = |point| {
        inverse
            .apply_point(PointIn::new(point))
            .into_inner()
            .truncate()
    };
    Aabb2::from_points([chart(leg.from), chart(leg.to)]).expanded(reserve)
}

/// Whether the move from `a` to `b` descends into stock at the entry feed.
fn uses_entry_feed(a: PathPoint, b: PathPoint) -> bool {
    b.kind.is_entry()
        || (b.kind == MoveKind::Link && a.xy() == b.xy() && b.z_chart_depth < a.z_chart_depth)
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
                cutter.clear_above(stock.as_ref(), Unit3::Z, a, b),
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
}

//! The prepared stream of moves the judge has accepted, and the stock the
//! operation reports left.

use chipwise_cam::engine::{AdaptiveGap, OperationFrame};
use chipwise_camcore::{
    link::{PreparedIntent, PreparedLeg, PreparedSource, PreparedStream},
    pattern::PreparedJudge,
};
use chipwise_geom::{Point3, PointIn, Unit3};
use chipwise_toolpath::{Feed, MoveKind as Kind, OpId, ToolId};

use crate::section::{LevelGap, MoveKind, PathPoint, PostedModel};

pub(super) struct Schedule {
    pub(super) stream: PreparedStream,
    pub(super) gaps: Vec<AdaptiveGap>,
    /// Running chord id for motion offered to the judge.
    chord: u32,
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
            travel_feed: None,
        }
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
        match judge.offer(self.stream.axis, &legs) {
            Ok(()) => {
                self.stream.legs.extend(legs);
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
        let position = |p: PathPoint| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::new(p.x, p.y, p.z_chart_depth)))
                .into_inner()
        };
        let (a, b) = (position(from), position(to));
        // Heights that agree to rounding give a move too short to be one.
        if a.distance(b) <= MIN_LEG_MM {
            return;
        }
        let cut_feed = Feed::PerMinute(model.cut_feed_mm_min);
        let entry_feed = Feed::PerMinute(model.entry_feed_mm_min);
        let ramp_feed = Feed::PerMinute(model.ramp_feed_mm_min);
        let (kind, feed, intent) = match to.kind {
            MoveKind::Rapid => (Kind::Rapid, Feed::Rapid, PreparedIntent::Travel),
            MoveKind::Retract => (Kind::Retract, cut_feed, PreparedIntent::Travel),
            MoveKind::Link if uses_entry_feed(from, to) => {
                (Kind::Plunge, entry_feed, PreparedIntent::Travel)
            }
            // Travel through cleared space runs at the machine's top feed
            // when the planner knows it.
            MoveKind::Link | MoveKind::Descent => (
                Kind::Link,
                self.travel_feed.map_or(cut_feed, Feed::PerMinute),
                PreparedIntent::Travel,
            ),
            MoveKind::Cut | MoveKind::WallContour => (Kind::Cut, cut_feed, PreparedIntent::Remove),
            MoveKind::Lead => (Kind::Lead, cut_feed, PreparedIntent::Remove),
            MoveKind::Plunge => (Kind::Plunge, entry_feed, PreparedIntent::Remove),
            MoveKind::Ramp => (Kind::Ramp, ramp_feed, PreparedIntent::Remove),
        };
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

/// Whether the move from `a` to `b` descends into stock at the entry feed.
fn uses_entry_feed(a: PathPoint, b: PathPoint) -> bool {
    b.kind.is_entry()
        || (b.kind == MoveKind::Link && a.xy() == b.xy() && b.z_chart_depth < a.z_chart_depth)
}

/// Shorter than this, two poses are one. The toolpath's own continuity
/// limit is 1e-6 mm.
const MIN_LEG_MM: f64 = 1e-5;

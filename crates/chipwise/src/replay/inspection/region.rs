//! Bind a continuous inspection to this exact planned prefix. No samples,
//! final volumes, posted programs or prior inspection results participate.

use super::{MAX_MOVES, Playback, Point, ReplayError, StockShape, Transform, check_canceled};
use chipwise_dexel::stock::region::{Evidence, Inspector, Limit, Profile};
use chipwise_geom::array::Pose;
use std::sync::atomic::{AtomicBool, Ordering};

/// A closed rectangle or volume in setup coordinates, at a planned clock.
/// A point witness proves neither the whole region full nor a volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StockRegion {
    /// The region is disjoint from the original blank.
    OutsideBlank,
    /// Prior cutting envelopes cover all possible stock in the region.
    Covered,
    /// A point in the region lies strictly inside surviving stock.
    InteriorPoint(Point),
    /// Neither a whole-region proof nor an interior witness was established.
    Unresolved(RegionUncertainty),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionUncertainty {
    /// An original blank, compatible remount or portion of motion is missing.
    History,
    /// Motion or profile bounds do not settle the question.
    Motion,
    /// A possible boundary or an inset prevents a decision.
    Boundary,
    /// The bounded search ran out of work.
    Budget,
}

// Signed permutations preserve axes and rectangles exactly. The origin
// translations can round. Accumulate their error across ALL earlier setups.
#[derive(Clone, Copy)]
struct Mount {
    axes: [(usize, f64); 3],
    shift: Point,
    error: f64,
}

impl Mount {
    const CURRENT: Self = Self {
        axes: [(0, 1.), (1, 1.), (2, 1.)],
        shift: [0.; 3],
        error: 0.,
    };

    fn prior(self, map: Transform) -> Option<Self> {
        let mut result = self;
        for (out, (axis, sign)) in self.axes.into_iter().enumerate() {
            // map sends this stage to the prior frame. Invert its row.
            let i = (0..3).find(|&i| map[4 * i + axis].abs() == 1.)?;
            let s = sign * map[4 * i + axis];
            let t = map[4 * i + 3];
            result.axes[out] = (i, s);
            result.shift[out] -= s * t;
            result.error += 8. * f64::EPSILON * (1. + self.shift[out].abs() + t.abs());
        }
        (result.error.is_finite() && result.shift.iter().all(|v| v.is_finite())).then_some(result)
    }

    fn point(self, p: Point) -> Point {
        std::array::from_fn(|i| self.shift[i] + self.axes[i].1 * p[self.axes[i].0])
    }

    fn pose(self, p: Pose) -> Pose {
        Pose {
            tip: self.point(p.tip),
            axis: self.axes.map(|(i, s)| s * p.axis[i]),
        }
    }

    fn blank(self, shape: StockShape) -> StockShape {
        match shape {
            StockShape::Box { min, max } => {
                let [a, b] = [min, max].map(|p| self.point(p));
                StockShape::Box {
                    min: std::array::from_fn(|i| a[i].min(b[i])),
                    max: std::array::from_fn(|i| a[i].max(b[i])),
                }
            }
            StockShape::Cylinder { start, end, radius } => StockShape::Cylinder {
                start: self.point(start),
                end: self.point(end),
                radius,
            },
        }
    }
}

impl Playback {
    /// Inspect a setup-aligned closed box or rectangle of planned stock.
    /// The two bounds are actual work positions in mm, including the slice
    /// coordinate. The clock is a zero-based move index plus fraction, as
    /// for [Self::inspect_stock]. A move at fraction zero contributes its
    /// starting pose. No feed timing or decoded program is substituted.
    pub fn inspect_region(
        &self,
        min: Point,
        max: Point,
        clock: f64,
        canceled: &AtomicBool,
    ) -> Result<StockRegion, ReplayError> {
        use RegionUncertainty as Why;
        check_canceled(canceled)?;
        if !min.into_iter().chain(max).all(|v| v.abs() <= 1e7)
            || (0..3).any(|i| min[i] > max[i])
            || (0..3).filter(|&i| min[i] < max[i]).count() < 2
        {
            return Err("Stock inspection requires ordered bounds spanning a rectangle or box in setup coordinates".into());
        }
        let count = self.inspection_count(clock)?;
        let Some((blank, previous)) = self.history() else {
            return Ok(StockRegion::Unresolved(Why::History));
        };
        let mut stages = vec![(self, Mount::CURRENT, count, clock)];
        let mut frame = Mount::CURRENT;
        let mut moves = count;
        for (prior, transform) in &previous {
            check_canceled(canceled)?;
            let Some(next) = frame.prior(*transform) else {
                return Ok(StockRegion::Unresolved(Why::History));
            };
            frame = next;
            let n = prior.motion.moves.len();
            moves = moves.saturating_add(n);
            stages.push((prior.as_ref(), frame, n, n as f64));
        }
        if stages.iter().any(|(play, ..)| !play.inspection_complete) {
            return Ok(StockRegion::Unresolved(Why::History));
        }
        if moves > MAX_MOVES {
            return Ok(StockRegion::Unresolved(Why::Budget));
        }
        let inspect = || {
            let mut query = Inspector::new(frame.blank(blank), frame.error, min, max, canceled)?;
            let mut nodes = 1usize << 19;
            for (play, mount, n, at) in stages.into_iter().rev() {
                let machine = play.machine.as_ref();
                // Keep only the current assembly. A tool change rebuilds
                // its profile, even across stages with equal tool numbers.
                let mut tool = None::<(usize, Profile)>;
                let mut spans = Vec::new();
                for (i, m) in play.motion.moves[..n].iter().enumerate() {
                    if canceled.load(Ordering::Relaxed) {
                        return Err(Limit::Canceled);
                    }
                    let Some(index) = m.tool else {
                        if m.is_non_cutting() {
                            continue;
                        }
                        return Err(Limit::Motion);
                    };
                    if tool.as_ref().is_none_or(|(id, _)| *id != index) {
                        tool = Some((
                            index,
                            Profile::new(play.tools.get(index).ok_or(Limit::Motion)?)?,
                        ));
                    }
                    let (_, profile) = tool.as_ref().ok_or(Limit::Motion)?;
                    let end = (at - i as f64).clamp(0., 1.);
                    spans.push((0., end));
                    while let Some((a, b)) = spans.pop() {
                        nodes = nodes.checked_sub(1).ok_or(Limit::Budget)?;
                        if canceled.load(Ordering::Relaxed) {
                            return Err(Limit::Canceled);
                        }
                        let error = m
                            .inspection_chord_error(machine, profile.reach(), [a, b])
                            .ok_or(Limit::Motion)?;
                        // The threshold only controls refinement. Every
                        // accepted chord still carries its full error.
                        let mid = a.midpoint(b);
                        if error > 0.002 && b - a > 1. / 1024. && a < mid && mid < b {
                            spans.push((mid, b));
                            spans.push((a, mid));
                            continue;
                        }
                        query = query.chord(
                            profile,
                            mount.pose(m.pose(machine, a)),
                            mount.point(m.pose(machine, b).tip),
                            error + mount.error,
                            !m.is_non_cutting(),
                        )?;
                    }
                }
            }
            query.finish()
        };
        let result = inspect();
        check_canceled(canceled)?;
        Ok(match result {
            Ok(Evidence::OutsideBlank) => StockRegion::OutsideBlank,
            Ok(Evidence::Covered) => StockRegion::Covered,
            Ok(Evidence::InteriorPoint(point)) => StockRegion::InteriorPoint(point),
            Err(Limit::Budget) => StockRegion::Unresolved(Why::Budget),
            Err(Limit::Motion) => StockRegion::Unresolved(Why::Motion),
            Err(Limit::Boundary) => StockRegion::Unresolved(Why::Boundary),
            Err(Limit::Canceled) => return Err(ReplayError::Canceled),
        })
    }
}

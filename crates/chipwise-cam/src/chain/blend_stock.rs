//! A bounded rounded corner can pass through material removed earlier.
//! Only grant the interior of straight, uncompensated blocks. In particular
//! the approaching cut stops at departure, never at the skipped vertex.

use super::*;
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_kinematics::{Lowered, LoweredItem};
use chipwise_stockview::{
    motion::StockMotion,
    proof::{Budget, Clearance, Policy},
};
use chipwise_toolpath::{CompensationSide, Feed, Pose};

fn compensated(m: &TcpMove) -> bool {
    m.tag
        .as_ref()
        .is_some_and(|t| t.wear.is_some() || t.compensation != CompensationSide::Off)
}

/// A fixed-axis flat end mill finishing a horizontal cut while starting
/// its fed lift (or entering it from a feed descent). Through the entire
/// turn the cutter progresses along the cutting block, at or above its
/// programmed floor. Up to the top of the blank the raised cylinder is
/// contained in the nominal cutting cylinder at the same lateral station.
/// This is authorization, not prior removal. The body must still clear.
pub(super) fn cut_transition(
    before: &TcpMove,
    after: &TcpMove,
    assembly: &Assembly,
    axis: Unit3,
    top: f64,
) -> bool {
    let (cut, vertical) = match (before.semantic, after.semantic) {
        (MoveKind::Cut, MoveKind::Retract) if after.to[2] > after.from[2] => (before, after),
        (MoveKind::Link, MoveKind::Cut) if before.from[2] > before.to[2] => (after, before),
        _ => return false,
    };
    axis == Unit3::Z
        && tcp::blend_candidate(cut)
        && !compensated(cut)
        && matches!(vertical.motion, TcpMotion::Linear)
        && matches!((vertical.feed, cut.feed), (Feed::PerMinute(v), Feed::PerMinute(c)) if v > 0. && v <= c && c.is_finite())
        && vertical.from[..2] == vertical.to[..2]
        && vertical.from[3..] == vertical.to[3..]
        && !vertical.flags.rewind
        && !compensated(vertical)
        && cut.from[2] == cut.to[2]
        && matches!(assembly.cutter().shape(), CutterShape::Flat { .. })
        && (cut.from[2] + assembly.cutter().flute_length().min(assembly.stickout())).next_down()
            > top
}

/// A single forward cursor over the *lowered* operations. No dependence on
/// the stock saved by planning, which could name edited or omitted paths.
pub(super) struct History<'a> {
    stock: &'a dyn StockView,
    runs: &'a [Vec<&'a TcpMove>],
    tools: &'a [(&'a Assembly, bool)],
    cursor: (usize, usize),
    active: Option<(usize, StockMotion)>,
    proof: Budget<'static>,
    tolerance: f64,
    rounding: f64,
}

pub(super) fn eligible(lowered: &Lowered, paths: &[Toolpath]) -> Vec<bool> {
    let mut flags = vec![true; lowered.ops.len()];
    for curve in &lowered.splines {
        flags[curve.op] = false;
    }
    for item in &lowered.items {
        match item {
            LoweredItem::Cycle(cycle) => {
                for m in &cycle.expanded {
                    flags[m.op] = false;
                }
            }
            LoweredItem::Move(m)
                if compensated(m)
                    || lowered
                        .tools
                        .get(m.tool)
                        .is_none_or(|tool| tool.id != paths[m.op].tool)
                    || lowered.ops[m.op] != paths[m.op].op =>
            {
                flags[m.op] = false
            }
            _ => {}
        }
    }
    flags
}

impl<'a> History<'a> {
    pub(super) fn new(
        stock: &'a dyn StockView,
        runs: &'a [Vec<&'a TcpMove>],
        tools: &'a [(&'a Assembly, bool)],
        tolerance: f64,
        rounding: f64,
    ) -> Self {
        Self {
            stock,
            runs,
            tools,
            cursor: (0, 0),
            active: None,
            proof: Budget::new(32_000_000, 32 * 1024 * 1024, &|| false),
            tolerance,
            rounding,
        }
    }

    fn select(&mut self, op: usize) -> Option<&mut StockMotion> {
        let assembly = self.tools[op].0;
        if self.active.is_none() {
            self.active = Some((op, StockMotion::new(self.stock, assembly).ok()?));
        }
        let (index, active) = self.active.as_mut()?;
        if *index != op {
            active.change_tool(assembly).ok()?;
            *index = op;
        }
        Some(active)
    }

    pub(super) fn before(
        &mut self,
        corner: (usize, usize),
        axis: Unit3,
        radius: impl Fn(&TcpMove) -> f64 + Copy,
    ) -> Option<&StockMotion> {
        if self.cursor > corner || !self.tolerance.is_finite() {
            return None;
        }
        while self.cursor <= corner {
            let (op, i) = self.cursor;
            let moves = &self.runs[op];
            if !self.tools[op].1 || i + 1 >= moves.len() {
                self.cursor = if op == corner.0 {
                    (op, corner.1 + 1)
                } else {
                    (op + 1, 0)
                };
                continue;
            }
            self.cursor.1 += 1;
            let m = moves[i];
            if i == 0
                || !m.semantic.is_cutting()
                || m.motion != TcpMotion::Linear
                || m.flags.rewind
                || !m.tip_feed_mm_min().is_some_and(|v| v.is_finite() && v > 0.)
                || m.from[3..] != m.to[3..]
            {
                continue;
            }
            let (prev, next) = (moves[i - 1], moves[i + 1]);
            if prev.to != m.from
                || m.to != next.from
                || matches!(prev.motion, TcpMotion::Arc { .. })
                || matches!(next.motion, TcpMotion::Arc { .. })
            {
                continue;
            }
            let from = corner_chord(prev, m, self.tolerance, radius).map_or(m.from, |c| c[1]);
            let to = corner_chord(m, next, self.tolerance, radius).map_or(m.to, |c| c[0]);
            let pose = |p: Joints| Pose {
                tip: Point3::new(p[0], p[1], p[2]),
                axis,
            };
            let (from, to) = (pose(from), pose(to));
            if from.tip.distance(to.tip) <= 2. * self.rounding {
                continue;
            }
            self.select(op)?;
            let (_, motion) = self.active.as_mut()?;
            let decision = motion
                .advance(
                    from,
                    to,
                    true,
                    true,
                    self.rounding,
                    Policy {
                        cutter_gap: 0.,
                        body_gap: 0.,
                        allow_retrace: false,
                    },
                    &mut self.proof,
                )
                .ok()?;
            if !matches!(decision, Clearance::Clear) {
                return None;
            }
        }
        Some(self.select(corner.0)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{AssemblyGeometry, Cutter};
    use chipwise_geom::Aabb3;
    use chipwise_kinematics::Source;

    fn tool(shape: CutterShape) -> Assembly {
        Assembly::new(
            Cutter::new(shape, 3.).unwrap(),
            AssemblyGeometry {
                stickout: 5.,
                shank_diameter: 1.,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap()
    }

    fn leg(a: f64, b: f64) -> TcpMove {
        TcpMove {
            motion: TcpMotion::Linear,
            semantic: MoveKind::Cut,
            from: [a, 0., 0., 0., 0., 0.],
            to: [b, 0., 0., 0., 0., 0.],
            feed: Feed::PerMinute(1200.),
            spindle_rpm: None,
            start_s: 0.,
            duration_s: 1.,
            achievable_duration_s: None,
            tool: 0,
            op: 0,
            source: Source { span: 0, index: 0 },
            stations: Box::default(),
            tag: None,
            flags: Default::default(),
        }
    }

    #[test]
    fn a_skipped_vertex_and_the_shoulders_of_a_ball_are_not_previous_removal() {
        let blank = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-6., -2., -1.),
                max: Point3::new(2., 2., 1.),
            }),
            0.01,
        )
        .unwrap();
        let probe = tool(CutterShape::Flat { diameter: 0.1 });
        let flat = tool(CutterShape::Flat { diameter: 2. });
        let ball = tool(CutterShape::Ball { diameter: 2. });
        let incoming = leg(-6., -5.);
        let cut = leg(-5., 0.);
        let mut exit = leg(0., 0.);
        exit.to[1] = 4.;
        let travel = leg(0., 1.);
        let runs = [vec![&incoming, &cut, &exit], vec![&travel, &travel]];
        let clear = |tool: &Assembly, x: f64, y: f64| {
            let tools = [(tool, true), (&probe, true)];
            let mut history = History::new(&blank, &runs, &tools, 0.5, 0.005);
            let motion = history.before((1, 0), Unit3::Z, |_| 1.).unwrap();
            let point = Point3::new(x, y, 0.1);
            let result = motion
                .fixed(
                    point,
                    point,
                    Unit3::Z,
                    false,
                    0.,
                    &mut Budget::new(1_000_000, 1_000_000, &|| false),
                )
                .unwrap();
            matches!(result, Clearance::Clear)
        };
        // A 1 mm setback ends removal at X -1. X +0.2 would
        // incorrectly be clear if the cut ran to the origin.
        assert!(clear(&flat, -1., 0.));
        assert!(!clear(&flat, 0.2, 0.));
        assert!(clear(&flat, -3., 0.8));
        assert!(clear(&ball, -3., 0.));
        assert!(!clear(&ball, -3., 0.8));
        let mut lift = leg(0., 0.);
        lift.to[2] = 2.;
        lift.semantic = MoveKind::Retract;
        assert!(cut_transition(&cut, &lift, &flat, Unit3::Z, 1.));
        assert!(!cut_transition(&cut, &lift, &ball, Unit3::Z, 1.));
    }
}

//! Last stock-side check of the geometry actually selected. Search may use
//! cheap estimates to rank or reject candidates, never to clear this check.
use chipwise_geom::{Point3, Unit3, tolerance::ToleranceBudget};
use chipwise_stockview::{
    Assembly, CommitOptions, StockView, lowered,
    motion::StockMotion,
    proof::{Budget, Clearance, Policy, Stop},
};
use chipwise_toolpath::{CycleKind, MoveKind, OpId, Span, Toolpath};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::pipeline::{
    CancellationToken, LinkRefusal, PlanError, PlanErrorKind, Stage, StockMotionFailure,
};

use super::check::Motion;

// Each new query has its own finite refinement allowance. A late
// transfer must not depend on the difficulty of earlier accepted moves.
// Retained temporary history is charged across the entire operation.
const WORK: usize = 4_000_000;
const BYTES: usize = 32 * 1024 * 1024;

fn refusal(
    op: &OpId,
    leg: Option<(usize, usize)>,
    start: Option<Point3>,
    failure: StockMotionFailure,
) -> PlanError {
    let location = match failure {
        StockMotionFailure::Contact { point, .. } => Some(point),
        StockMotionFailure::Unresolved { .. } => start,
    };
    let mut error = PlanError::new(
        op,
        Stage::Linking,
        location,
        PlanErrorKind::CollisionUnresolved,
        failure.to_string(),
    );
    error.link_refusal = Some(LinkRefusal::StockMotion { leg, failure });
    error
}

pub(super) fn stopped(
    op: &OpId,
    leg: Option<(usize, usize)>,
    start: Option<Point3>,
    stop: Stop,
) -> PlanError {
    match stop {
        Stop::Invalid => PlanError::new(
            op,
            Stage::Linking,
            start,
            PlanErrorKind::InvalidInput,
            "Cannot check stock clearance with invalid motion or geometry.",
        ),
        Stop::Canceled => PlanError::new(
            op,
            Stage::Linking,
            start,
            PlanErrorKind::Cancelled,
            "Planning was cancelled.",
        ),
        Stop::Unknown(reason) => refusal(
            op,
            leg,
            start,
            StockMotionFailure::Unresolved {
                component: None,
                reason,
            },
        ),
    }
}

fn checked(
    op: &OpId,
    leg: Option<(usize, usize)>,
    start: Point3,
    result: Result<Clearance, Stop>,
) -> Result<(), PlanError> {
    let failure = match result {
        Ok(Clearance::Clear | Clearance::Retrace) => return Ok(()),
        Ok(Clearance::Contact { component, point }) => StockMotionFailure::Contact {
            component,
            point: Point3::from_array(point),
        },
        Ok(Clearance::Unknown { component, reason }) => StockMotionFailure::Unresolved {
            component: Some(component),
            reason,
        },
        Err(stop) => return Err(stopped(op, leg, Some(start), stop)),
    };
    Err(refusal(op, leg, Some(start), failure))
}

/// Final continuous stock check for canonical motion, independent of
/// strategy, linking implementation and cache provenance. Positive margins
/// imposed by the strategy remain a separate requirement. This check never
/// grants cutting privileges to links or rapids.
pub fn certify_stock_path(
    stock: &dyn StockView,
    assembly: &Assembly,
    path: &Toolpath,
    tolerance: ToleranceBudget,
    token: &CancellationToken,
) -> Result<(), PlanError> {
    Approval::new(stock, assembly, &path.op, token)?
        .path(path, assembly, tolerance, 0.0, 0.0)
        .map(drop)
}

/// Check representability of the exact stock command stream used by
/// [certify_stock_before_expansion]. This grants no clearance. It lets
/// an existing geometric proof be checked against a new feed clock.
pub fn stock_clock_valid(path: &Toolpath, assembly: &Assembly, tolerance: ToleranceBudget) -> bool {
    stock_command_stream(path, assembly, tolerance).is_ok()
}

fn stock_command_stream(
    path: &Toolpath,
    assembly: &Assembly,
    tolerance: ToleranceBudget,
) -> Result<chipwise_stockview::Lowered, chipwise_stockview::StockError> {
    // This is the geometric parameter clock. For a feed per revolution
    // only the sequence is used, never the synthetic elapsed time.
    lowered(
        path,
        CommitOptions {
            budget: tolerance,
            spindle_rpm: Some(1.0),
            ..Default::default()
        },
        0.0,
        None,
        assembly.reach(),
    )
}

/// Check ordered canonical program input before machine expansion. This
/// omits only the visualization route of a reposition request. The caller
/// must check every actual expanded leg with a stock-backed PoseClearance.
/// An unexpanded request has no clearance authority.
pub fn certify_stock_before_expansion<'a>(
    stock: &dyn StockView,
    paths: impl IntoIterator<Item = (&'a Toolpath, &'a Assembly)>,
    tolerance: ToleranceBudget,
    cancel: Option<&AtomicBool>,
) -> Result<(), PlanError> {
    let mut prior: Option<StockMotion> = None;
    for (path, assembly) in paths {
        let result = match prior.take() {
            Some(mut motion) => motion.change_tool(assembly).map(|_| motion),
            None => StockMotion::new(stock, assembly),
        };
        let stock = result.map_err(|stop| stopped(&path.op, None, None, stop))?;
        let approval = Approval {
            stock,
            op: &path.op,
            cancel,
            #[cfg(test)]
            test_fault: Default::default(),
        };
        prior = Some(approval.through(path, assembly, tolerance, 0.0, 0.0, &mut 0, true)?);
    }
    Ok(())
}

pub(super) struct Approval<'a> {
    stock: StockMotion,
    op: &'a OpId,
    cancel: Option<&'a AtomicBool>,
    #[cfg(test)]
    test_fault: super::TestFault,
}

impl<'a> Approval<'a> {
    pub(super) fn new(
        stock: &dyn StockView,
        assembly: &Assembly,
        op: &'a OpId,
        token: &'a CancellationToken,
    ) -> Result<Self, PlanError> {
        token.check(op, Stage::Linking)?;
        let stock =
            StockMotion::for_path(stock, assembly).map_err(|stop| stopped(op, None, None, stop))?;
        Ok(Self {
            stock,
            op,
            cancel: Some(token.flag()),
            #[cfg(test)]
            test_fault: Default::default(),
        })
    }

    #[cfg(test)]
    pub(super) fn with_test_fault(mut self, test_fault: super::TestFault) -> Self {
        self.test_fault = test_fault;
        self
    }

    fn check_cancel(&self) -> Result<(), PlanError> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(PlanError::new(
                self.op,
                Stage::Linking,
                None,
                PlanErrorKind::Cancelled,
                "Planning was cancelled.",
            ));
        }
        Ok(())
    }

    /// Short candidate queries are speculative. A miss, including exhaustion,
    /// only declines the candidate. The accepted path is checked separately.
    pub(super) fn route(&self, motions: &[Motion], gap: f64) -> bool {
        let cancel = || self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let mut budget = Budget::new(WORK, BYTES, &cancel);
        motions.iter().all(|motion| {
            matches!(
                self.stock.travel(
                    motion.start().tip,
                    motion.end().tip,
                    motion.axis,
                    gap,
                    &mut budget
                ),
                Ok(Clearance::Clear)
            )
        })
    }

    pub(super) fn station(&self, at: Point3, axis: Unit3, gap: f64) -> bool {
        let cancel = || self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let mut budget = Budget::new(WORK, BYTES, &cancel);
        matches!(
            self.stock.travel(at, at, axis, gap, &mut budget),
            Ok(Clearance::Clear)
        )
    }

    /// The final station must provide its actual reason when a fallback
    /// is impossible, including an interrupted query or exhausted budget.
    pub(super) fn require_station(
        &self,
        at: Point3,
        axis: Unit3,
        gap: f64,
    ) -> Result<(), PlanError> {
        let cancel = || self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let mut budget = Budget::new(WORK, BYTES, &cancel);
        let decision = self.stock.travel(at, at, axis, gap, &mut budget);
        self.check_cancel()?;
        checked(self.op, None, at, decision).map_err(|mut error| {
            if error.kind == PlanErrorKind::CollisionUnresolved {
                // Keep the actionable R point in the planning diagnostic.
                // The finding carries its independent interior witness.
                error.location = Some(at);
                error.message = format!(
                    "{} Raise the hole's R plane to allow {gap} mm of clearance.",
                    error.message
                );
            }
            error
        })
    }

    /// Walk all emitted spans, including implicit cycle transfers and
    /// withdrawals. A straight peck sequence covers the same axial plunge
    /// and retraces subintervals of it. All those poses require body
    /// clearance. A shifted return has no such representation.
    pub(super) fn path(
        self,
        path: &Toolpath,
        assembly: &Assembly,
        tolerance: ToleranceBudget,
        travel_gap: f64,
        body_gap: f64,
    ) -> Result<StockMotion, PlanError> {
        self.through(
            path, assembly, tolerance, travel_gap, body_gap, &mut 0, false,
        )
    }

    fn through(
        mut self,
        path: &Toolpath,
        assembly: &Assembly,
        tolerance: ToleranceBudget,
        travel_gap: f64,
        body_gap: f64,
        index: &mut usize,
        defer_reposition: bool,
    ) -> Result<StockMotion, PlanError> {
        self.check_cancel()?;
        let refuse = |tip, detail| {
            PlanError::new(
                self.op,
                Stage::Linking,
                tip,
                PlanErrorKind::CollisionUnresolved,
                detail,
            )
        };
        if path
            .spans
            .iter()
            .any(|span| matches!(span, Span::Cycle {cycle,..} if cycle.kind == CycleKind::FineBore))
        {
            return Err(refuse(
                None,
                "Cannot prove a shifted cycle withdrawal from an axial stroke.".into(),
            ));
        }
        let stream = stock_command_stream(path, assembly, tolerance).map_err(|error| {
            if let chipwise_stockview::StockError::Toolpath(errors) = &error
                && let Some(first) = errors.first()
            {
                return PlanError::new(
                    self.op,
                    Stage::Validation,
                    first.location,
                    PlanErrorKind::StockValidation(Box::new(first.clone())),
                    first.to_string(),
                );
            }
            refuse(None, format!("Cannot bound the stock path. {error}"))
        })?;
        let cancel = || self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let mut budget = Budget::new(WORK, BYTES, &cancel);
        let mut compensated = false;
        for (i, leg) in stream.moves.iter().enumerate() {
            if defer_reposition && matches!(path.spans[leg.span], Span::Reposition { .. }) {
                continue;
            }
            *index = leg.span;
            let retained = budget.stats().bytes;
            budget = Budget::new(WORK, BYTES, &cancel);
            budget.reserve(retained).map_err(|stop| {
                stopped(
                    self.op,
                    Some((leg.span, leg.item)),
                    Some(leg.from.tip),
                    stop,
                )
            })?;
            self.check_cancel()?;
            let curved = match &path.spans[leg.span] {
                Span::ConstantAxis { moves, .. } => moves[leg.item].curve.radius().is_some(),
                Span::Spline { .. } => true,
                _ => false,
            };
            let tag = match &path.spans[leg.span] {
                Span::ConstantAxis { moves, .. } => Some(&moves[leg.item].tag),
                Span::Simultaneous { samples, .. } => Some(&samples[leg.item].tag),
                Span::Spline { tag, .. } => Some(tag),
                _ => None,
            };
            let mut credit = !compensated
                && tag
                    .is_none_or(|tag| tag.compensation == chipwise_toolpath::CompensationSide::Off);
            if let Some(change) = tag.and_then(|tag| tag.wear) {
                compensated = change != chipwise_toolpath::CompensationChange::Off;
                credit = false;
            }
            let error = if curved { stream.chord_bound_mm } else { 0.0 };
            let cutting = leg.kind.is_cutting();
            // A scheduled peck's exact axial return over the previous
            // plunge is the only rapid re-entry eligible for retrace.
            let peck = leg.kind == MoveKind::Rapid
                && matches!(&path.spans[leg.span], Span::ConstantAxis {moves,..}
                    if moves[leg.item].tag.chip_clearance)
                && (leg.to.tip - leg.from.tip).dot(leg.from.axis.get()) < 0.;
            let feed_link = leg.kind == MoveKind::Link
                && matches!(&path.spans[leg.span],
                Span::ConstantAxis { moves,.. } if moves[leg.item].feed != chipwise_toolpath::Feed::Rapid);
            // A mutation control may expose this one invalid feed link to
            // independent replay. It grants no cut and leaves history intact.
            #[cfg(test)]
            if feed_link
                && !curved
                && leg.from.axis == leg.to.axis
                && matches!(self.test_fault, super::TestFault::IgnoreLinkStock(link)
                    if link.has_endpoints(leg.from.tip, leg.to.tip))
            {
                continue;
            }
            let policy = Policy {
                cutter_gap: travel_gap,
                body_gap: if cutting || leg.kind == MoveKind::Retract {
                    body_gap
                } else {
                    travel_gap
                },
                allow_retrace: credit
                    && (peck || (feed_link && travel_gap == 0.) || leg.kind == MoveKind::Retract),
            };
            let check = |answer| checked(self.op, Some((leg.span, leg.item)), leg.from.tip, answer);
            if let Some(rise) = tag.and_then(|t| t.axial_rise.as_ref()) {
                let invalid = || {
                    refuse(
                        Some(leg.from.tip),
                        "Inconsistent axial withdrawal command.".into(),
                    )
                };
                let Span::ConstantAxis { moves, axis } = &path.spans[leg.span] else {
                    return Err(invalid());
                };
                let motion = &moves[leg.item];
                if !credit
                    || leg.kind != MoveKind::Retract
                    || *axis != leg.from.axis
                    || *axis != leg.to.axis
                    || leg.from.tip != motion.curve.start()
                    || leg.to.tip != motion.curve.end()
                {
                    return Err(invalid());
                }
                let height = rise.distance(motion, *axis).ok_or_else(invalid)?;
                check(
                    self.stock
                        .axial_rise(leg.from, leg.to.tip, height, policy, &mut budget),
                )?;
                continue;
            }
            // A zero-gap non-cutting feed can land on or traverse an
            // earlier floor. The provider proves the entire footprint and
            // body, and requires a clear start for any descent.
            if feed_link
                && credit
                && error == 0.
                && !curved
                && travel_gap == 0.
                && leg.from.axis == leg.to.axis
            {
                let result = self.stock.covered_feed(
                    leg.from.tip,
                    leg.to.tip,
                    leg.from.axis,
                    body_gap,
                    &mut budget,
                );
                match result {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(stop) => check(Err(stop))?,
                }
            }
            // An indexed lift expressed in part coordinates can acquire
            // a lateral component. Prove containment of the actual line,
            // without treating its intent as an axial retrace.
            if leg.kind == MoveKind::Retract
                && credit
                && travel_gap == 0.
                && !curved
                && leg.from.axis == leg.to.axis
                && matches!(&path.spans[leg.span], Span::ConstantAxis { moves,.. }
                    if matches!(moves[leg.item].feed, chipwise_toolpath::Feed::PerMinute(f) | chipwise_toolpath::Feed::PerRevolution(f) if f.is_finite() && f>0.))
            {
                match self.stock.withdrawal(
                    leg.from.tip,
                    leg.to.tip,
                    leg.from.axis,
                    body_gap,
                    &mut budget,
                ) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(stop) => check(Err(stop))?,
                }
            }
            // A cycle returns along the same axis to the R plane, then
            // reverses its approach. Keep the shared R station explicitly.
            // With a tilted axis the two separately rounded displacements
            // need not be collinear as floating-point vectors.
            if let Span::Cycle { holes, .. } = &path.spans[leg.span]
                && leg.kind == MoveKind::Retract
                && holes[leg.item].retract > 0.
            {
                let station = chipwise_toolpath::Pose {
                    tip: holes[leg.item].top,
                    axis: leg.to.axis,
                };
                check(self.stock.advance(
                    leg.from,
                    station,
                    false,
                    credit,
                    0.,
                    policy,
                    &mut budget,
                ))?;
                check(self.stock.advance(
                    station,
                    leg.to,
                    false,
                    credit,
                    0.,
                    Policy {
                        allow_retrace: false,
                        ..policy
                    },
                    &mut budget,
                ))?;
            } else {
                let result = self.stock.advance(
                    leg.from,
                    leg.to,
                    cutting,
                    credit,
                    error,
                    policy,
                    &mut budget,
                );
                check(result)?;
            }
            // The end pose is exact even when the interior of the previous
            // arc or turning move needed an enclosure. Preserve this pose for
            // a vertical withdrawal without treating the chord as exact.
            // The withdrawal may be the first leg of the next offer. Keep
            // the terminal pose on the same branch as its supporting cut.
            if cutting
                && (curved || leg.from.axis != leg.to.axis)
                && stream
                    .moves
                    .get(i + 1)
                    .is_none_or(|next| !next.kind.is_cutting())
            {
                check(self.stock.advance(
                    leg.to,
                    leg.to,
                    true,
                    credit,
                    0.0,
                    Policy {
                        cutter_gap: 0.0,
                        body_gap,
                        allow_retrace: false,
                    },
                    &mut budget,
                ))?;
            }
        }
        self.check_cancel()?;
        Ok(self.stock)
    }
}

/// Check a one-span-per-leg offer, tracking its first refusal and advancing
/// only this branch of the judge. A rejected trial is discarded as a unit.
pub(crate) fn certify_offer(
    branch: &mut Option<StockMotion>,
    incoming: &dyn StockView,
    assembly: &Assembly,
    path: &Toolpath,
    tolerance: ToleranceBudget,
    token: &CancellationToken,
    failed: &mut usize,
) -> Result<(), PlanError> {
    let approval = match branch.take() {
        None => Approval::new(incoming, assembly, &path.op, token)?,
        Some(stock) => Approval {
            stock,
            op: &path.op,
            cancel: Some(token.flag()),
            #[cfg(test)]
            test_fault: Default::default(),
        },
    };
    *branch = Some(approval.through(path, assembly, tolerance, 0., 0., failed, false)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{Aabb3, Curve3};
    use chipwise_stockview::{AnalyticStock, Component, StockBlank};
    use chipwise_toolpath::{CompensationChange, Feed, Move, ToolId};

    fn flat(radius: f64) -> Assembly {
        Assembly::new(
            Cutter::new(
                CutterShape::Flat {
                    diameter: 2.0 * radius,
                },
                4.,
            )
            .unwrap(),
            AssemblyGeometry {
                stickout: 8.,
                shank_diameter: 2. * radius,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap()
    }

    fn blank() -> AnalyticStock {
        AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-3., -3., -1.),
                max: Point3::new(3., 3., 0.),
            }),
            0.01,
        )
        .unwrap()
    }

    fn path(name: &str, from: Point3, legs: &[(MoveKind, Point3)]) -> Toolpath {
        let mut previous = from;
        let moves = legs
            .iter()
            .map(|&(kind, to)| {
                let curve = Curve3::line(previous, to).unwrap();
                previous = to;
                Move {
                    kind,
                    curve,
                    feed: Feed::PerMinute(500.),
                    tag: Default::default(),
                }
            })
            .collect();
        Toolpath {
            op: OpId(name.into()),
            tool: ToolId(name.into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        }
    }

    #[test]
    fn exit_depends_on_exact_path_and_on_the_cut_preceding_it() {
        let top = Point3::Z;
        let bottom = -Point3::Z * 0.5;
        let check = |path| {
            certify_stock_path(
                &blank(),
                &flat(1.),
                &path,
                ToleranceBudget::finishing(),
                &CancellationToken::default(),
            )
        };
        let withdrawal = |to| {
            path(
                "drill",
                top,
                &[(MoveKind::Plunge, bottom), (MoveKind::Retract, to)],
            )
        };
        check(withdrawal(top)).unwrap();
        let shifted = check(withdrawal(top + Point3::X * 0.01)).unwrap_err();
        assert_eq!(shifted.kind, PlanErrorKind::CollisionUnresolved);
        let early = check(path(
            "drill",
            top,
            &[
                (MoveKind::Rapid, bottom),
                (MoveKind::Plunge, bottom - Point3::Z * 0.1),
            ],
        ))
        .unwrap_err();
        let location = early.location.unwrap();
        assert!(location.z < 0. && location.z > bottom.z);
        assert!(matches!(early.link_refusal, Some(LinkRefusal::StockMotion {
            leg: Some((0,0)),
            failure: StockMotionFailure::Contact { component: Component::Cutter, point }
        }) if point == location));
        check(withdrawal(top)).unwrap();
    }

    #[test]
    fn an_arc_endpoint_survives_the_break_between_a_cut_and_its_lift() {
        let stock = blank();
        let tool = flat(0.5);
        let token = CancellationToken::default();
        let tolerance = ToleranceBudget::finishing();
        let center = -Point3::Z * 0.5;
        let a = center + Point3::X;
        let b = center + Point3::Y;
        let mut cut = path("arc", a, &[(MoveKind::Cut, b)]);
        let Span::ConstantAxis { moves, .. } = &mut cut.spans[0] else {
            unreachable!()
        };
        moves[0].curve = Curve3::arc_from_center(a, b, center, Unit3::Z, 0.).unwrap();
        let lift = |to| path("arc", b, &[(MoveKind::Retract, to)]);
        let high = b + Point3::Z;
        let up = lift(high);
        let mut joined = cut.clone();
        joined.spans.extend(up.spans.clone());
        certify_stock_path(&stock, &tool, &joined, tolerance, &token).unwrap();

        let offer = |state: &mut Option<StockMotion>, part: &Toolpath| {
            certify_offer(state, &stock, &tool, part, tolerance, &token, &mut 0)
        };
        let mut state = None;
        offer(&mut state, &cut).unwrap();
        offer(&mut state.clone(), &up).unwrap();
        // A sideways departure would catch the uncut outside wall.
        assert!(offer(&mut state.clone(), &lift(high + 0.1 * Point3::Y)).is_err());
        // No permission at an interior chord vertex: it is an approximation.
        let stream = stock_command_stream(&cut, &tool, tolerance).unwrap();
        assert!(stream.moves.len() > 1);
        let mid = stream.moves[0].to.tip;
        let off = path("arc", mid, &[(MoveKind::Retract, mid + Point3::Z)]);
        assert!(offer(&mut state, &off).is_err());
        let Span::ConstantAxis { moves, .. } = &mut cut.spans[0] else {
            unreachable!()
        };
        moves[0].tag.compensation = chipwise_toolpath::CompensationSide::Right;
        let mut other = None;
        offer(&mut other, &cut).unwrap();
        assert!(offer(&mut other, &up).is_err());
    }

    #[test]
    fn exact_landing_requires_the_same_tool_and_compensation_interval() {
        let top = Point3::Z;
        let floor = -Point3::Z * 0.5;
        let tool = flat(1.);
        let stock = blank();
        let budget = ToleranceBudget::finishing();
        let cut = path(
            "first",
            top,
            &[(MoveKind::Plunge, floor), (MoveKind::Retract, top)],
        );
        let land = path("other", top, &[(MoveKind::Link, floor)]);
        // An identical profile in a different operation is insufficient.
        assert!(
            certify_stock_before_expansion(&stock, [(&cut, &tool), (&land, &tool)], budget, None)
                .is_err()
        );
        let mut joined = path(
            "first",
            top,
            &[
                (MoveKind::Plunge, floor),
                (MoveKind::Retract, top),
                (MoveKind::Lead, top + Point3::X),
                (MoveKind::Lead, top),
                (MoveKind::Link, floor),
            ],
        );
        let check = |path: &Toolpath| {
            certify_stock_path(&stock, &tool, path, budget, &CancellationToken::default())
        };
        check(&joined).unwrap();
        let Span::ConstantAxis { moves, .. } = &mut joined.spans[0] else {
            unreachable!()
        };
        moves[2].tag.wear = Some(CompensationChange::Left);
        moves[3].tag.wear = Some(CompensationChange::Off);
        assert!(check(&joined).is_err());
    }

    #[test]
    fn an_axial_rise_binds_both_stations_and_requires_clearance_at_the_join() {
        use chipwise_toolpath::{AxialRise, ValidateOptions};
        let n = Unit3::from_unit(Point3::new(0., 0.6, 0.8)).unwrap();
        let q = Point3::new(0.2, -0.3, -0.4);
        let stock = blank();
        let assembly = flat(0.4);
        let token = CancellationToken::default();
        let make = |h: f64| {
            let high = q + n.get() * h;
            let mut cut = path(
                "lift",
                q + Point3::X,
                &[(MoveKind::Cut, q), (MoveKind::Retract, high)],
            );
            let Span::ConstantAxis { axis, moves } = &mut cut.spans[0] else {
                unreachable!()
            };
            *axis = n;
            moves[1].tag.axial_rise = Some(Box::new(AxialRise::new(q, high, n).unwrap()));
            cut
        };
        let check = |cut: &Toolpath, gap| {
            Approval::new(&stock, &assembly, &cut.op, &token)
                .unwrap()
                .path(cut, &assembly, ToleranceBudget::finishing(), gap, 0.)
        };
        let cut = make(2.);
        let roundtrip: Toolpath =
            serde_json::from_slice(&serde_json::to_vec(&cut).unwrap()).unwrap();
        let key = crate::link::stock_command_key(&cut).unwrap().geometry;
        roundtrip.validate(&ValidateOptions::default()).unwrap();
        assert!(check(&roundtrip, 0.).is_ok());
        assert!(check(&roundtrip, 0.01).is_err());
        // The cutter is still surrounded by stock at this station.
        // Even an exactly authorized lift cannot claim a free join there.
        assert!(check(&make(0.1), 0.).is_err());
        assert!(AxialRise::new(q, q + n.get() * 2. + 0.001 * Point3::X, n).is_none());
        for mutation in 0..5 {
            let mut changed = cut.clone();
            let Span::ConstantAxis { axis, moves } = &mut changed.spans[0] else {
                unreachable!()
            };
            let Curve3::Line { from, to } = &mut moves[1].curve else {
                unreachable!()
            };
            match mutation {
                0 => to.x = to.x.next_up(),
                1 => from.y = from.y.next_down(),
                2 => *axis = Unit3::from_unit(Point3::new(0., -0.6, 0.8)).unwrap(),
                3 => moves[1].kind = MoveKind::Link,
                _ => moves[1].tag.axial_rise = None,
            }
            assert_ne!(
                crate::link::stock_command_key(&changed).unwrap().geometry,
                key
            );
            if mutation != 4 {
                assert!(changed.validate(&ValidateOptions::default()).is_err());
                assert!(check(&changed, 0.).is_err());
            }
        }
    }

    #[test]
    fn only_a_fed_retract_can_use_the_covered_rising_chord() {
        let stock = blank();
        let assembly = flat(1.);
        let token = CancellationToken::default();
        let q = Point3::new(-3.4, -0.2, -0.45);
        let axis = Unit3::from_unit(Point3::new(0., 0.6, 0.8)).unwrap();
        let to = q + 4. * axis.get() + 0.002 * Point3::Y;
        let mut lift = path(
            "departure",
            q + 2. * Point3::X,
            &[(MoveKind::Cut, q), (MoveKind::Retract, to)],
        );
        let Span::ConstantAxis {
            axis: direction, ..
        } = &mut lift.spans[0]
        else {
            unreachable!()
        };
        *direction = axis;
        let check = |path: &Toolpath, gap| {
            Approval::new(&stock, &assembly, &path.op, &token)
                .unwrap()
                .path(path, &assembly, ToleranceBudget::finishing(), gap, 0.)
                .map(drop)
        };
        check(&lift, 0.).unwrap();
        let restored: Toolpath =
            serde_json::from_slice(&serde_json::to_vec(&lift).unwrap()).unwrap();
        check(&restored, 0.).unwrap();
        assert!(check(&lift, 0.01).is_err());
        for (kind, feed) in [
            (MoveKind::Retract, Feed::Rapid),
            (MoveKind::Rapid, Feed::PerMinute(100.)),
            (MoveKind::Link, Feed::PerMinute(100.)),
        ] {
            let mut transit = lift.clone();
            let Span::ConstantAxis { moves, .. } = &mut transit.spans[0] else {
                unreachable!()
            };
            moves[1].kind = kind;
            moves[1].feed = feed;
            assert!(check(&transit, 0.).is_err());
        }
        let Span::ConstantAxis { moves, .. } = &mut lift.spans[0] else {
            unreachable!()
        };
        moves[1].tag.compensation = chipwise_toolpath::CompensationSide::Right;
        assert!(check(&lift, 0.).is_err());
    }

    #[test]
    fn a_covered_level_feed_needs_zero_gap_the_same_offset_and_a_complete_strip() {
        let stock = blank();
        let assembly = flat(0.5);
        let a = Point3::new(-1., 0., -0.5);
        let b = Point3::new(1., 0., -0.5);
        let strip = |space| {
            let rail = Point3::Y * space;
            path(
                "strip",
                a,
                &[
                    (MoveKind::Cut, a - rail),
                    (MoveKind::Cut, b - rail),
                    (MoveKind::Cut, b + rail),
                    (MoveKind::Cut, a + rail),
                    (MoveKind::Cut, b + rail),
                    (MoveKind::Cut, b),
                    (MoveKind::Link, a),
                ],
            )
        };
        let token = CancellationToken::default();
        let check = |path: &Toolpath, gap| {
            Approval::new(&stock, &assembly, &path.op, &token)
                .unwrap()
                .path(path, &assembly, ToleranceBudget::finishing(), gap, 0.)
                .map(drop)
        };
        let mut clear = strip(0.25);
        check(&clear, 0.).unwrap();
        assert!(check(&clear, 0.001).is_err());
        assert!(check(&strip(0.5001), 0.).is_err());
        let mut fast = clear.clone();
        let Span::ConstantAxis { moves, .. } = &mut fast.spans[0] else {
            unreachable!()
        };
        moves[6].kind = MoveKind::Rapid;
        moves[6].feed = Feed::Rapid;
        assert!(check(&fast, 0.).is_err());
        let Span::ConstantAxis { moves, .. } = &mut clear.spans[0] else {
            unreachable!()
        };
        moves[5].tag.compensation = chipwise_toolpath::CompensationSide::Right;
        assert!(check(&clear, 0.).is_err());
    }

    /// A previously cut crescent at the outside corner of a face.
    /// At X<=12, Y>=-11, a point inside the second radius-3 disc is
    /// at most sqrt(5.922) from the first centre. Enlarging the stock
    /// admits a crescent outside the first cut at the same floor.
    #[test]
    fn a_corner_landing_uses_only_proved_air_outside_the_original_blank() {
        let a = Point3::new(13.4810563214913, -11.96928353808349, 4.2);
        let b = Point3::new(14.125355508888232, -12.301756952563816, 4.2);
        let path = path(
            "corner",
            a + Point3::X * 0.1,
            &[
                (MoveKind::Cut, a),
                (MoveKind::Retract, a + 3. * Point3::Z),
                (MoveKind::Link, b + 3. * Point3::Z),
                (MoveKind::Link, b + 0.5 * Point3::Z),
                (MoveKind::Link, b),
            ],
        );
        let check = |x, y| {
            let stock = AnalyticStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::new(-12., y, -1.),
                    max: Point3::new(x, 11., 6.),
                }),
                0.01,
            )
            .unwrap();
            certify_stock_path(
                &stock,
                &flat(3.),
                &path,
                ToleranceBudget::finishing(),
                &CancellationToken::default(),
            )
        };
        check(12., -11.).unwrap();
        assert!(check(17., -15.).is_err());
    }

    #[test]
    fn a_tilted_landing_needs_a_complete_previously_cut_floor() {
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::splat(-1.8),
                max: Point3::splat(1.8),
            }),
            0.01,
        )
        .unwrap();
        let tool = flat(1.5);
        // The declared unit direction and scaled descent are exactly
        // collinear. Renormalizing here can move X by one bit.
        let axis = Unit3::from_unit(Point3::new(0.6, 0.8, 0.)).unwrap();
        let side = Point3::new(0.8, -0.6, 0.);
        let a = Point3::new(2.4, 3.2, 0.);
        let mut branch = StockMotion::new(&stock, &tool).unwrap();
        let mut budget = Budget::new(32_000_000, 32 * 1024 * 1024, &|| false);
        let pose = |tip| chipwise_toolpath::Pose { tip, axis };
        let policy = Policy {
            cutter_gap: 0.,
            body_gap: 0.,
            allow_retrace: false,
        };
        for offset in [side, -side] {
            let dz = 3. * Point3::Z;
            assert_eq!(
                branch
                    .advance(
                        pose(offset - dz),
                        pose(offset + dz),
                        true,
                        true,
                        0.,
                        policy,
                        &mut budget,
                    )
                    .unwrap(),
                Clearance::Clear
            );
            let landing = branch
                .clone()
                .covered_feed(a, Point3::ZERO, axis, 0., &mut budget)
                .unwrap();
            assert_eq!(landing, offset == -side);
        }
        let almost = Point3::new(a.x.next_up(), a.y, a.z);
        assert!(
            !branch
                .covered_feed(almost, Point3::ZERO, axis, 0., &mut budget)
                .unwrap()
        );
        let shift = 0.001 * side;
        assert!(
            !branch
                .covered_feed(a + shift, Point3::ZERO, axis, 0., &mut budget)
                .unwrap()
        );
        branch.change_tool(&tool).unwrap();
        assert!(
            !branch
                .covered_feed(a, Point3::ZERO, axis, 0., &mut budget)
                .unwrap()
        );
    }

    #[test]
    fn empty_samples_cannot_substitute_for_a_missing_original_or_history() {
        use chipwise_stockview::{StockError, StockModel};
        struct EmptyVotes(bool);
        impl StockModel for EmptyVotes {
            fn bounds(&self) -> Aabb3 {
                Aabb3 {
                    min: -Point3::ONE,
                    max: Point3::ONE,
                }
            }
            fn pitch(&self) -> f64 {
                0.1
            }
            fn is_empty(&self) -> bool {
                true
            }
            fn contains(&self, _: Point3) -> bool {
                false
            }
            fn height(&self, _: Point3, _: Unit3) -> Result<Option<f64>, StockError> {
                Ok(None)
            }
            fn mesh(&self) -> Result<Option<chipwise_geom::TriMesh>, StockError> {
                Ok(None)
            }
            fn dexel_blank(&self) -> Option<StockBlank> {
                self.0.then_some(StockBlank::Cylinder {
                    start: -Point3::Z,
                    end: Point3::Z,
                    radius: 1.,
                })
            }
        }
        let check = |stock: &dyn StockView, z, token: &CancellationToken| {
            certify_stock_path(
                stock,
                &flat(0.25),
                &path(
                    "empty",
                    Point3::new(-3., 0., z),
                    &[(MoveKind::Rapid, Point3::new(3., 0., z))],
                ),
                ToleranceBudget::finishing(),
                token,
            )
        };
        let live = CancellationToken::default();
        assert!(check(&EmptyVotes(false), 5., &live).is_err());
        assert!(check(&EmptyVotes(true), 0., &live).is_err());
        check(&EmptyVotes(true), 5., &live).unwrap();
        let stop = CancellationToken::default();
        stop.cancel();
        assert_eq!(
            check(&EmptyVotes(true), 5., &stop).unwrap_err().kind,
            PlanErrorKind::Cancelled
        );
        check(&EmptyVotes(true), 5., &live).unwrap();
    }

    #[test]
    fn lateral_transfer_depends_on_tool_order_and_wear() {
        // The slot is two millimetres wide. A smaller tool clears the
        // centre with a positive gap, but not until it has been cut.
        let left = Point3::new(-2., 0., -0.5);
        let right = Point3::new(2., 0., -0.5);
        let mut slot = path(
            "slot",
            left,
            &[
                (MoveKind::Lead, left + Point3::X),
                (MoveKind::Cut, right - Point3::X),
                (MoveKind::Lead, right),
            ],
        );
        let cross = |z| {
            path(
                "travel",
                Point3::new(-0.5, 0., z),
                &[(MoveKind::Rapid, Point3::new(0.5, 0., z))],
            )
        };
        let check = |slot: &Toolpath, radius, z| {
            let (first, second, travel) = (flat(1.), flat(radius), cross(z));
            certify_stock_before_expansion(
                &blank(),
                [(slot, &first), (&travel, &second)],
                ToleranceBudget::finishing(),
                None,
            )
        };
        check(&slot, 0.5, -0.25).unwrap();
        assert!(check(&slot, 1.2, -0.25).is_err());
        let Span::ConstantAxis { moves, .. } = &mut slot.spans[0] else {
            unreachable!()
        };
        moves[0].tag.wear = Some(CompensationChange::Left);
        moves[2].tag.wear = Some(CompensationChange::Off);
        let blocked = check(&slot, 0.5, -0.25).unwrap_err();
        assert_eq!(blocked.op.0, "travel");
        check(&slot, 0.5, 1.).unwrap();
    }
}

//! A surface run has two free ends. A turn from one stroke into another
//! consumes both adjacent ends, so wait for the actual checked connection
//! before spending either end on a lead. The final stroke is flushed in
//! State::finish. This is only used with immutable incoming stock.

use super::*;

impl State {
    pub(super) fn run_eligible(checks: &Checks<'_, '_, '_>, pass: &ResolvedPass) -> bool {
        checks.options.leads.at_run_ends
            && pass.info.wear.is_none()
            && !pass.info.prepared_entry
            && pass.samples.iter().all(|p| p.axis == pass.samples[0].axis)
    }

    pub(in crate::link) fn piece(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        item: PieceOrder,
        retry_after_prefix: bool,
    ) -> Result<Outcome, PlanError> {
        if self.pending.is_none() {
            return self.emit_piece(checks, surface, pass, item, retry_after_prefix, None);
        }
        checks
            .env
            .cancellation
            .check(&checks.job.op, crate::pipeline::Stage::Linking)?;
        let previous = self.end.expect("pending departure");
        checks.reset_avoid();
        checks.machine.seed(Some(previous.pose()));
        if Self::run_eligible(checks, pass)
            && previous.pose().axis == pass.samples[0].axis
            && let Some(connection) = self.stay_down(
                checks,
                pass,
                Lead::bare(at(&pass.samples[0])),
                &tag(pass.info.id),
            )?
        {
            return self.emit_piece(
                checks,
                surface,
                pass,
                item,
                retry_after_prefix,
                Some(connection),
            );
        }

        // A lead-out might have a clear withdrawal yet block the route
        // to the next cut. In that case retry from the unchanged tip.
        let mark = self.checkpoint(checks.cut_track);
        self.leave_run(checks, surface)?;
        let extended = self.end.is_some_and(|end| end.lead.motion.is_some());
        let attempt = self.emit_piece(checks, surface, pass, item, retry_after_prefix, None);
        if matches!(attempt, Ok(Outcome::Cut(()))) {
            return attempt;
        }
        self.restore(mark, checks.cut_track);
        if !extended
            || attempt
                .as_ref()
                .is_err_and(|e| !super::super::recovery::obstruction(e))
        {
            return attempt;
        }
        let retry = self.emit_piece(checks, surface, pass, item, retry_after_prefix, None);
        if let Ok(Outcome::Cut(())) = retry {
            let n = self.reports.len();
            let prior = &mut self.reports[n - 2];
            prior.lead_out = super::super::LeadSelection::Axial;
            prior.lead_out_blocked = Some(LeadBlock::Approach);
            prior.lead_out_at = Some(previous.pose().tip);
        }
        retry
    }

    /// Commit a checked departure for an exposed end. Until then the
    /// previous report names the unmodified end of its last cutting move.
    pub(super) fn leave_run(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
    ) -> Result<(), PlanError> {
        let previous = self.end.expect("pending cut");
        let candidates = self
            .pending
            .take()
            .expect("pending departure")
            .choices(checks);
        checks.reset_avoid();
        checks.machine.seed(Some(previous.pose()));
        let upper = raise(surface, checks.options.clearance.retract_distance);
        let (exit, why) = self.select_exit(checks, &candidates, upper, 1)?;
        // at_run_ends always permits an unmodified endpoint. The
        // connection or final withdrawal still has to pass its own checks.
        let (out, cutting) = exit.expect("bare exit allowed");
        let report = self.reports.last_mut().expect("pending departure");
        report.lead_out = out.selection;
        report.lead_out_blocked = why.map(|(block, _)| block);
        report.lead_out_obstacle = why.and_then(|(_, obstacle)| obstacle);
        report.lead_out_at = why.map(|_| previous.pose().tip);
        if let Some(motion) = out.outermost() {
            let tag = tag(previous.pass);
            self.spans
                .extend(out.motions(false).map(|m| motion_span(m, checks.job, &tag)));
            self.end = Some(Endpoint {
                lead: out,
                tangent: Some(motion.curve.tangent_at(motion.curve.length())),
                cut_here: cutting,
                lift_back_angle: None,
                ..previous
            });
        }
        Ok(())
    }
}

/// Rank a roll by how much motion could be in stock and how close
/// that motion comes to an axial plunge. This never authorizes travel:
/// each candidate must independently pass every normal link check.
pub(super) fn approach_cost(
    checks: &Checks<'_, '_, '_>,
    motion: Motion,
) -> Result<Option<f64>, PlanError> {
    let length = motion.curve.length();
    if extra_descent(motion, length) <= ANGULAR_EPS || checks.stock_clear(motion, false, 0.)? {
        return Ok(Some(0.));
    }
    // Prefix sweeps, not a succession of clear points. A failed or
    // indeterminate query leaves that whole interval charged as cutting.
    let (mut air, mut upper) = (0., length);
    for _ in 0..4 {
        let s = (air + upper) * 0.5;
        let Some((curve, _)) = entry::split(motion.curve, s) else {
            break;
        };
        if checks.stock_clear(Motion { curve, ..motion }, false, 0.)? {
            air = s;
        } else {
            upper = s;
        }
    }
    let exposed = length - air;
    let extra = extra_descent(motion, exposed);
    if extra <= ANGULAR_EPS {
        return Ok(Some(0.));
    }
    // A roll should enter from the side. If it adds descent beyond
    // the cut slope, any portion moving more axially than laterally
    // must be in air. When that is unproven try another lead, then the
    // operation's permitted entry styles. This is a geometric choice,
    // not a machining limit for a particular tool.
    let into_cut = -motion.curve.tangent_at(length).get().dot(motion.axis.get());
    if extra + into_cut.max(0.) > std::f64::consts::FRAC_1_SQRT_2 + ANGULAR_EPS {
        return Ok(None);
    }
    // Prefer a shorter possible bite. For equal lengths favor the roll
    // that adds less axial motion to the natural cutting tangent.
    Ok(Some(exposed / (1. - extra)))
}

/// Walking back from the cut, the upward component of the tangent on a
/// circular arc is a cos(theta) + b sin(theta). Count only descent added
/// by the lead, above the slope already required by the cut itself.
fn extra_descent(motion: Motion, exposed: f64) -> f64 {
    let Curve3::Arc { center, to, .. } = motion.curve else {
        return 1.;
    };
    let axis = motion.axis.get();
    let a = -motion
        .curve
        .tangent_at(motion.curve.length())
        .get()
        .dot(axis);
    let radius = to.distance(center);
    let b = (center - to).dot(axis) / radius;
    let theta = exposed / radius;
    let peak = if b >= 0. && chipwise_trig::atan2(b, a) <= theta {
        chipwise_trig::hypot(a, b)
    } else {
        let (s, c) = chipwise_trig::sin_cos(theta);
        (a * c + b * s).max(a)
    };
    (peak - a.max(0.)).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Point3, Vec3, glam::DQuat};

    #[test]
    fn descent_bound_follows_the_whole_uncleared_arc() {
        for frame in [DQuat::IDENTITY, DQuat::from_rotation_y(1.89)] {
            for slope in [-0.6_f64, 0., 0.6] {
                for bank in [0., 0.35, std::f64::consts::FRAC_PI_2] {
                    let t = DQuat::from_rotation_y(slope) * Vec3::X;
                    let (s, c) = chipwise_trig::sin_cos(bank);
                    let n = DQuat::from_rotation_y(slope) * Vec3::new(0., c, s);
                    let to = Point3::new(3., -2., 4.);
                    let center = to + frame * n;
                    let axis = Unit3::new(frame * Vec3::Z).unwrap();
                    let curve = Curve3::arc_from_center(
                        to + 2. * (frame * n),
                        to,
                        center,
                        Unit3::new(frame * t.cross(n)).unwrap(),
                        CURVE_EPS,
                    )
                    .unwrap();
                    let motion = Motion {
                        curve,
                        axis,
                        kind: MoveKind::Lead,
                    };
                    let end = curve.length();
                    for exposed in [0.0, 0.1 * end, 0.6 * end, end] {
                        let speed = |s| -curve.tangent_at(s).get().dot(axis.get());
                        let samples = (0..=1024)
                            .map(|i| speed(end - exposed * i as f64 / 1024.))
                            .fold(0., f64::max);
                        let actual = extra_descent(motion, exposed);
                        let measured = samples - speed(end).max(0.);
                        assert!(
                            actual + 1e-10 >= measured && actual - measured < 2e-6,
                            "{actual} vs {measured}"
                        );
                    }
                }
            }
        }
    }
}

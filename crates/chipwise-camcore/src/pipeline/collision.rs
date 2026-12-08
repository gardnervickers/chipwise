//! Ordered recovery at a blocked sample. Accepted poses keep the final
//! precedence decision and never bypass assembly or cutting clearance.

use chipwise_contact::{Locator, PoseReport};
use chipwise_geom::{
    Point3, Unit3,
    tolerance::{ToleranceStage, ToleranceUse},
};
use chipwise_toolpath::PoseSample;

use crate::{
    axis::{AxisDecision, AxisRequest, ObstacleKind, PassPoint},
    select::obstacles::AvoidHit,
};

use super::{
    CollisionResponse, OpInput, PlanError, PlanErrorKind, PoseHit, Stage,
    precedence::{GuideCast, contact_floor, select},
    resolve::{PassResolver, ResolveCtx, pose},
};

impl PassResolver<'_, '_, '_> {
    pub(super) fn avoid_pose(
        &self,
        sample: &PoseSample,
        stage: Stage,
    ) -> Result<Option<AvoidHit<'_>>, PlanError> {
        let ResolveCtx {
            job, env, sweep, ..
        } = self.context;
        self.avoids.map_or(Ok(None), |avoids| {
            avoids
                .pose_hit(env.assembly, pose(sample), sweep)
                .map_err(|error| PlanError::contact(&job.op, stage, Some(sample.tip), error))
        })
    }

    fn recovered_pose_clear(&self, sample: &PoseSample) -> Result<bool, PlanError> {
        // The searches below try many blocked poses, and the report on a
        // buried tool is slow because it resolves how deep the tool is. A
        // boundary point inside the tool proves the same verdict first.
        if self.proves_blocked(sample) {
            return Ok(false);
        }
        Ok(
            self.pose_clear(&self.pose_report(sample, Stage::Clearance)?)
                && self.avoid_pose(sample, Stage::Clearance)?.is_none()
                && self.machine_pose(sample).is_none(),
        )
    }

    pub(super) fn recover(
        &self,
        recovery: Recovery<'_, '_>,
    ) -> Result<Option<Recovered>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let Recovery {
            locator,
            sample,
            point,
            projection,
            request,
            decision,
            previous,
            report,
            pass_id,
            avoid,
            machine,
            accept,
        } = recovery;
        // Use the failing certified assembly margin, with scene insertion
        // order breaking ties. A cutting-only blockage belongs to the part.
        let obstacle = avoid
            .map(|_| ObstacleKind::Avoid)
            .or_else(|| {
                report
                    .clearance
                    .per_obstacle
                    .iter()
                    .filter(|obstacle| obstacle.lower_bound < 0.0)
                    .min_by(|a, b| a.lower_bound.total_cmp(&b.lower_bound))
                    .map(|obstacle| ObstacleKind::from(obstacle.obstacle_kind))
            })
            .or_else(|| {
                (report.gouge.lower_bound < -env.tolerance.total()).then_some(ObstacleKind::Part)
            })
            .or_else(|| machine.map(|_| ObstacleKind::Machine));
        let mut blocked_contact = None;
        for response in responses(job) {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            match *response {
                CollisionResponse::TiltAway {
                    max_tilt,
                    directions,
                } => {
                    if let Some((point, request)) = point.zip(request)
                        && let Some(mut recovered) = self.tilt(
                            sample,
                            point,
                            request,
                            (locator, projection),
                            previous,
                            TiltSearch {
                                max_tilt,
                                directions,
                                accept,
                            },
                        )?
                    {
                        if let Some(decision) = &mut recovered.decision {
                            decision.collision_obstacle = obstacle;
                        }
                        if recovered.split_before {
                            blocked_contact.get_or_insert(recovered);
                        } else {
                            return Ok(Some(recovered));
                        }
                    }
                }
                CollisionResponse::Lift { max } => {
                    if !matches!(projection, GuideCast::CheckOnly)
                        && let Some((sample, lift)) =
                            self.lift(sample, previous.map(|prior| prior.sample), max, accept)?
                    {
                        return Ok(Some(Recovered {
                            sample,
                            policy_normal: None,
                            decision: decision.map(|mut decision| {
                                decision.collision_obstacle = obstacle;
                                decision
                            }),
                            lift: Some(lift),
                            machine_error_rad: 0.0,
                            incoming_contact: None,
                            split_before: false,
                        }));
                    }
                }
                CollisionResponse::Trim => return Ok(blocked_contact),
                CollisionResponse::Fail | CollisionResponse::Sequence(_) => break,
            }
        }
        if let Some(avoid) = avoid {
            return Err(avoid.error(job, Stage::Clearance, Some(pass_id)));
        }
        if let Some(blocked) = blocked_contact
            && let Some(previous) = previous
        {
            return Err(PlanError::new(
                &job.op,
                Stage::Clearance,
                Some(previous.sample.tip.lerp(blocked.sample.tip, 0.5)),
                PlanErrorKind::CollisionUnresolved,
                "The incoming tilted cutting chord exceeds or could not certify the contact allowance.",
            ));
        }
        if let Some(hit) = machine.filter(|_| self.pose_clear(report)) {
            return Err(PlanError::machine(&job.op, Stage::Clearance, hit.clone()));
        }
        let message = if report.clearance.ok {
            "The cutting edge cannot be certified clear of the part and its allowance.".into()
        } else {
            report.clearance.worst.as_ref().map_or_else(
                || "Tool assembly clearance could not be certified at this pose.".into(),
                |hit| format!("The tool assembly cannot clear {}.", hit.obstacle_name),
            )
        };
        let mut error = PlanError::new(
            &job.op,
            Stage::Clearance,
            Some(sample.tip),
            PlanErrorKind::CollisionUnresolved,
            message,
        );
        if let Some(hit) = &report.clearance.worst
            && hit.margin < 0.0
        {
            error.assembly_contact = Some(Box::new(hit.clone()));
        }
        Err(error)
    }

    fn tilt(
        &self,
        sample: &PoseSample,
        point: PassPoint,
        request: AxisRequest,
        locate: (Option<&Locator<'_>>, GuideCast),
        previous: Option<Previous<'_>>,
        search: TiltSearch<'_>,
    ) -> Result<Option<Recovered>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let (locator, projection) = locate;
        let TiltSearch {
            max_tilt,
            directions,
            accept,
        } = search;
        const RINGS: usize = 8;
        let axis = request.desired.get();
        let tangent = point.feed_direction.get();
        let basis = Unit3::new(axis.cross(tangent).cross(axis))
            .unwrap_or_else(|| request.desired.any_orthonormal_pair().0)
            .get();
        let lateral = axis.cross(basis);
        let mut candidates = Vec::new();
        for ring in 1..=RINGS {
            let (sin, cos) = (max_tilt * ring as f64 / RINGS as f64).sin_cos();
            for ray in 0..directions {
                let (b, a) = (std::f64::consts::TAU * ray as f64 / directions as f64).sin_cos();
                let Some(proposed) = Unit3::new(axis * cos + (basis * a + lateral * b) * sin)
                else {
                    continue;
                };
                let Ok(selected) = select(job, env, point.guide, request, Some(proposed)) else {
                    continue;
                };
                if selected.decision.error_rad <= max_tilt + 1e-12
                    && sample.axis.angle_to(&selected.decision.final_axis) > 1e-12
                {
                    candidates.push(selected);
                }
            }
        }
        // Stable sorting preserves ring/azimuth order for numerical ties.
        candidates.sort_by(|a, b| a.decision.error_rad.total_cmp(&b.decision.error_rad));
        let mut tested = Vec::<Unit3>::new();
        let mut blocked_contact = None;
        for candidate in candidates {
            let decision = candidate.decision;
            let axis = decision.final_axis;
            if tested.iter().any(|prior| prior.angle_to(&axis) <= 1e-12) {
                continue;
            }
            let Some((updated, policy_normal)) =
                self.try_relocate(sample, &point, axis, locator, projection)?
            else {
                tested.push(axis);
                continue;
            };
            if (sample.contact.is_some() && updated.contact.is_none())
                || !accept(&updated)
                || !self.recovered_pose_clear(&updated)?
            {
                tested.push(axis);
                continue;
            }
            if decision.after_collision.angle_to(&axis) > 1e-12 {
                let Some((raw, _)) = self.try_relocate(
                    sample,
                    &point,
                    decision.after_collision,
                    locator,
                    projection,
                )?
                else {
                    continue;
                };
                if !self.recovered_pose_clear(&raw)? {
                    // Other proposals for this same final direction may clear
                    // the obstacle before projection as well as after.
                    continue;
                }
            }
            tested.push(axis);
            if !self.incoming_clear(
                previous.map(|prior| prior.sample),
                &updated,
                Stage::Clearance,
            )? {
                continue;
            }
            let (incoming_contact, split_before) = if let Some((locator, (prior, guide))) = locator
                .zip(
                    previous
                        .and_then(|prior| prior.contact_guide.map(|guide| (prior.sample, guide))),
                ) {
                let bound = self.recheck_contact_chord(
                    locator,
                    [guide, contact_floor(job, env, &point, axis, projection)?],
                    [prior, &updated],
                    Stage::Clearance,
                )?;
                (bound, bound.is_none())
            } else {
                (None, false)
            };
            let recovered = Recovered {
                sample: updated,
                policy_normal,
                decision: Some(decision),
                lift: None,
                machine_error_rad: candidate.machine_error_rad,
                incoming_contact,
                split_before,
            };
            if !split_before {
                return Ok(Some(recovered));
            }
            blocked_contact.get_or_insert(recovered);
        }
        Ok(blocked_contact)
    }

    fn lift(
        &self,
        sample: &PoseSample,
        previous: Option<&PoseSample>,
        max: f64,
        accept: &dyn Fn(&PoseSample) -> bool,
    ) -> Result<Option<(PoseSample, f64)>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let mut candidate = sample.clone();
        candidate.contact = None;
        let mut check = |distance| {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            candidate.tip = sample.tip + sample.axis.get() * distance;
            Ok::<_, PlanError>(
                candidate.tip != sample.tip
                    && accept(&candidate)
                    && self.recovered_pose_clear(&candidate)?,
            )
        };
        // A scene can have disconnected clear intervals. Probe increasing
        // heights before refining the first sampled clear bracket.
        let mut low: f64 = 0.0;
        for i in 1..=16 {
            let mut high = max * (f64::from(i) / 16.0);
            if !check(high)? {
                low = high;
                continue;
            }
            let tol = env.tolerance.share(ToleranceStage::Contact);
            while high - low > tol {
                let middle = low.midpoint(high);
                if middle <= low || middle >= high {
                    break;
                }
                if check(middle)? {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let mut lifted = sample.clone();
            lifted.contact = None;
            lifted.tip = sample.tip + sample.axis.get() * high;
            if self.incoming_clear(previous, &lifted, Stage::Clearance)? {
                return Ok(Some((lifted, high)));
            }
            // The nearest clear pose may not be reachable from the previous
            // sample, but a higher pose in this bracket may have a clear chord.
            let upper = max * (f64::from(i) / 16.0);
            lifted.tip = sample.tip + sample.axis.get() * upper;
            if self.incoming_clear(previous, &lifted, Stage::Clearance)? {
                return Ok(Some((lifted, upper)));
            }
            low = upper;
        }
        Ok(None)
    }

    fn incoming_clear(
        &self,
        from: Option<&PoseSample>,
        to: &PoseSample,
        stage: Stage,
    ) -> Result<bool, PlanError> {
        let ResolveCtx { env, .. } = self.context;
        from.map_or(Ok(true), |from| {
            Ok(self
                .changed_chord_gouge_bound(from, to, stage, env.tolerance.total())?
                .is_some()
                && self.machine_chord(from, to).is_none())
        })
    }
}

pub(super) struct Recovery<'a, 'mesh> {
    pub locator: Option<&'a Locator<'mesh>>,
    pub sample: &'a PoseSample,
    pub point: Option<PassPoint>,
    pub projection: GuideCast,
    pub request: Option<AxisRequest>,
    pub decision: Option<AxisDecision>,
    pub previous: Option<Previous<'a>>,
    pub report: &'a PoseReport,
    pub pass_id: u32,
    pub avoid: Option<AvoidHit<'a>>,
    pub machine: Option<&'a PoseHit>,
    pub accept: &'a dyn Fn(&PoseSample) -> bool,
}

struct TiltSearch<'a> {
    max_tilt: f64,
    directions: usize,
    accept: &'a dyn Fn(&PoseSample) -> bool,
}

#[derive(Clone, Copy)]
pub(super) struct Previous<'a> {
    pub sample: &'a PoseSample,
    pub contact_guide: Option<(Point3, GuideCast)>,
}

pub(super) struct Recovered {
    pub sample: PoseSample,
    pub policy_normal: Option<Unit3>,
    pub decision: Option<AxisDecision>,
    pub lift: Option<f64>,
    pub machine_error_rad: f64,
    pub incoming_contact: Option<ToleranceUse>,
    pub split_before: bool,
}

fn responses<'a, 'job>(job: &'a OpInput<'job>) -> &'a [CollisionResponse<'job>] {
    match job.collision_response {
        CollisionResponse::Sequence(responses) => responses,
        _ => std::slice::from_ref(&job.collision_response),
    }
}

pub(super) fn validate_responses(job: &OpInput<'_>) -> Result<(), PlanError> {
    let valid = responses(job).iter().all(|response| match *response {
        CollisionResponse::TiltAway {
            max_tilt,
            directions,
        } => {
            max_tilt.is_finite()
                && max_tilt > 0.0
                && max_tilt <= std::f64::consts::PI
                && (1..=1024).contains(&directions)
        }
        CollisionResponse::Lift { max } => max.is_finite() && max > 0.0,
        CollisionResponse::Trim | CollisionResponse::Fail => true,
        CollisionResponse::Sequence(_) => false,
    });
    if !valid || responses(job).is_empty() {
        return Err(PlanError::new(
            &job.op,
            Stage::Clearance,
            None,
            PlanErrorKind::InvalidInput,
            "Supply a flat, nonempty collision response list, lift > 0 mm, and tilt in (0, π] with 1–1024 directions.",
        ));
    }
    Ok(())
}

pub(super) fn collision(
    job: &OpInput<'_>,
    location: Point3,
    message: impl Into<String>,
) -> Result<(), PlanError> {
    if trims(job) {
        Ok(())
    } else {
        Err(PlanError::new(
            &job.op,
            Stage::Clearance,
            Some(location),
            PlanErrorKind::CollisionUnresolved,
            message,
        ))
    }
}

/// Fail on a machine finding along a cutting chord unless the job trims.
pub(super) fn machine_collision(job: &OpInput<'_>, hit: PoseHit) -> Result<(), PlanError> {
    if trims(job) {
        Ok(())
    } else {
        Err(PlanError::machine(&job.op, Stage::Clearance, hit))
    }
}

pub(super) fn trims(job: &OpInput<'_>) -> bool {
    responses(job)
        .iter()
        .find(|response| matches!(response, CollisionResponse::Trim | CollisionResponse::Fail))
        .is_some_and(|response| matches!(response, CollisionResponse::Trim))
}

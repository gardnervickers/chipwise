//! Smooth the tool axis along checked pieces.

use super::*;

const POSE_GOUGE_RESOLUTION_MM: f64 = 1.0e-5;

impl PassResolver<'_, '_, '_> {
    pub(super) fn smooth(
        &self,
        work: &WorkPass,
        piece: &mut CheckedPass,
        locator: Option<&Locator<'_>>,
        options: SmoothingOptions,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        match (self.has_filters, self.avoids.is_some()) {
            (false, false) => {
                self.smooth_piece::<false, false>(work, piece, locator, options, tolerance)
            }
            (true, false) => {
                self.smooth_piece::<true, false>(work, piece, locator, options, tolerance)
            }
            (false, true) => {
                self.smooth_piece::<false, true>(work, piece, locator, options, tolerance)
            }
            (true, true) => {
                self.smooth_piece::<true, true>(work, piece, locator, options, tolerance)
            }
        }
    }

    fn smooth_piece<const FILTER: bool, const AVOID: bool>(
        &self,
        work: &WorkPass,
        checked: &mut CheckedPass,
        locator: Option<&Locator<'_>>,
        options: SmoothingOptions,
        tolerance: &mut ToleranceUse,
    ) -> Result<(), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let CheckedPass {
            pass: piece,
            policy_normals,
            ..
        } = checked;
        let Some(parameters) = &piece.guide_parameters else {
            return options.validate(&piece.samples, job, env);
        };
        let graph = job.policy.accessible_options().filter(|_| {
            piece.axis_decisions.iter().any(|axis| {
                axis.binding == crate::axis::AxisPriority::CollisionAvoidance
                    && axis.collision_obstacle.is_none()
            })
        });
        let options = if let Some(graph) = graph {
            SmoothingOptions {
                max_turn_per_mm: options.max_turn_per_mm.min(graph.max_turn_per_mm),
            }
        } else {
            options
        };
        let locator = locator.filter(|_| !matches!(&work.geometry, WorkGeometry::Guide(guide) if guide.projection == Projection::CheckOnly));
        let points = parameters
            .iter()
            .zip(&piece.samples)
            .enumerate()
            .map(|(i, (&s, sample))| {
                let previous_axis = i.checked_sub(1).map(|before| piece.samples[before].axis);
                policy_point(
                    work,
                    job,
                    Some(s),
                    sample,
                    previous_axis,
                    policy_normals.get(i).copied().flatten(),
                )
            })
            .collect::<Result<Option<Vec<_>>, _>>()?;
        let Some(points) = points else {
            return options.validate(&piece.samples, job, env);
        };
        let pinned = points
            .iter()
            .enumerate()
            .map(|(i, (point, _))| {
                let exact = request(job, env, point)?.freedom == AxisFreedom::Exact;
                Ok(exact || piece.off_contact.get(i).is_some_and(Option::is_some))
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        if pinned.iter().all(|&pin| pin) {
            return options.validate(&piece.samples, job, env);
        }
        let baseline = piece.samples.clone();
        let contact_share = env.tolerance.share(ToleranceStage::Contact);
        let clearance_numeric = contact_share / 3.0;
        let pose_gouge_numeric = locator.map_or(POSE_GOUGE_RESOLUTION_MM, |locator| {
            locator.numerical_tolerance().max(POSE_GOUGE_RESOLUTION_MM)
        });
        let comparison = ClearanceChecker::new(
            env.scene,
            env.assembly,
            SweepOptions {
                tolerance: clearance_numeric,
                ..self.context.sweep
            },
        )
        .map_err(|error| PlanError::contact(&job.op, Stage::Smoothing, None, error))?;
        let compare_pose = |sample: &PoseSample| {
            stats::record(|work| {
                work.pose_clearance_checks += 1;
                work.pose_gouge_checks += 1;
            });
            comparison
                .pose_report(sample.tip, sample.axis)
                .map_err(|error| {
                    PlanError::contact(&job.op, Stage::Smoothing, Some(sample.tip), error)
                })
        };
        let pose_depth = |sample: &PoseSample| {
            stats::record(|work| work.pose_gouge_checks += 1);
            gouge(env.scene, env.assembly, pose(sample), pose_gouge_numeric)
                .map(|report| report.depth)
                .map_err(|error| {
                    PlanError::contact(&job.op, Stage::Smoothing, Some(sample.tip), error)
                })
        };
        let mut baseline_margins = vec![None; baseline.len()];
        let mut baseline_depths = vec![None; baseline.len()];
        let used = options.adjust(
            &mut piece.samples,
            &pinned,
            job,
            env,
            |i, axis| {
                let Some((sample, _)) =
                    self.try_relocate(&baseline[i], &points[i].0, axis, locator, points[i].1)?
                else {
                    return Ok(None);
                };
                if sample.contact.is_some() != baseline[i].contact.is_some() {
                    return Ok(None);
                }
                if graph.is_some_and(|graph| {
                    let normal = sample
                        .contact
                        .as_ref()
                        .map_or(points[i].0.chart_normal, |contact| contact.normal);
                    normal.angle_to(&sample.axis) > graph.map.max_angle
                }) {
                    return Ok(None);
                }
                if (FILTER
                    && self
                        .selection_reason(
                            &sample,
                            work.info.depth,
                            matches!(points[i].1, GuideCast::CheckOnly),
                            false,
                        )
                        .is_some())
                    || (AVOID && self.avoid_pose(&sample, Stage::Smoothing)?.is_some())
                {
                    return Ok(None);
                }
                Ok(Some(sample))
            },
            (
                |i, sample| {
                    let report = compare_pose(sample)?;
                    if !self.pose_clear(&report) || self.machine_pose(sample).is_some() {
                        return Ok(false);
                    }
                    let margin = report.clearance.min_margin;
                    if margin < job.clearance_margin - clearance_numeric {
                        let before = match baseline_margins[i] {
                            Some(before) => before,
                            None => {
                                let before = compare_pose(&baseline[i])?.clearance.min_margin;
                                baseline_margins[i] = Some(before);
                                before
                            }
                        };
                        if margin < before.min(job.clearance_margin) - clearance_numeric {
                            return Ok(false);
                        }
                    }
                    // Gouge depth is nonnegative. When the candidate's
                    // certified or tightly witnessed depth fits the numeric
                    // allowance, every possible baseline passes the comparison.
                    if report.gouge.lower_bound >= -pose_gouge_numeric {
                        return Ok(true);
                    }
                    let depth = pose_depth(sample)?;
                    if depth <= pose_gouge_numeric {
                        return Ok(true);
                    }
                    let before = match baseline_depths[i] {
                        Some(before) => before,
                        None => {
                            let before = pose_depth(&baseline[i])?;
                            baseline_depths[i] = Some(before);
                            before
                        }
                    };
                    Ok(depth <= before + pose_gouge_numeric)
                },
                |i, from, to| {
                    if graph.is_some_and(|graph| {
                        !graph.can_turn(
                            from.axis,
                            to.axis,
                            parameters[i + 1] - parameters[i],
                            from.tip.distance(to.tip),
                        )
                    }) {
                        return Ok(None);
                    }
                    let check_only = matches!(points[i].1, GuideCast::CheckOnly);
                    // Contact has a hard stage cap. Using the share also
                    // prevents any increase beyond that share on a changed chord.
                    let bound = if let Some(&curve) = piece.curves.get(i)
                        && !matches!(curve, Curve3::Line { .. })
                        && from.axis == to.axis
                    {
                        let motion = FixedAxisCurve::new(curve, from.axis);
                        if FILTER
                            && self
                                .selection_chord(&motion, work.info.depth, check_only)
                                .is_some()
                        {
                            return Ok(None);
                        }
                        self.motion_gouge_bound(&motion, Stage::Smoothing, contact_share)?
                    } else {
                        if FILTER && self.selects_tip_motion(work.info.depth, check_only) {
                            let motion =
                                linear_move(job, env, Stage::Smoothing, pose(from), pose(to))?;
                            if self
                                .selection_chord(&motion, work.info.depth, check_only)
                                .is_some()
                            {
                                return Ok(None);
                            }
                        }
                        self.changed_chord_gouge_bound(from, to, Stage::Smoothing, contact_share)?
                    };
                    let Some(gouge_bound) = bound else {
                        return Ok(None);
                    };
                    // Lift intentionally leaves stock. Its checked chord has
                    // no intended contact locus to approximate.
                    let mut bound = ToleranceUse::default();
                    let lifted = piece
                        .off_contact
                        .get(i..=i + 1)
                        .is_some_and(|pair| pair.iter().any(Option::is_some));
                    if !lifted && let Some(locator) = locator {
                        let Some(contact_bound) = self.recheck_contact_chord(
                            locator,
                            [
                                contact_floor(job, env, &points[i].0, from.axis, points[i].1)?,
                                contact_floor(
                                    job,
                                    env,
                                    &points[i + 1].0,
                                    to.axis,
                                    points[i + 1].1,
                                )?,
                            ],
                            [from, to],
                            Stage::Smoothing,
                        )?
                        else {
                            return Ok(None);
                        };
                        bound.merge(&contact_bound);
                    }
                    record(
                        job,
                        &mut bound,
                        ToleranceStage::Contact,
                        Stage::Smoothing,
                        Some(from.tip),
                        gouge_bound,
                    )?;
                    Ok(Some(bound))
                },
            ),
        )?;
        tolerance.merge(&used);
        for (i, curve) in piece.curves.iter_mut().enumerate() {
            let from = &piece.samples[i];
            let to = &piece.samples[i + 1];
            if from.axis != to.axis || matches!(curve, Curve3::Line { .. }) {
                *curve = Curve3::Line {
                    from: from.tip,
                    to: to.tip,
                };
            }
        }
        for ((decision, sample), before) in piece
            .axis_decisions
            .iter_mut()
            .zip(&piece.samples)
            .zip(&baseline)
        {
            if sample.axis != before.axis {
                decision.final_axis = sample.axis;
                decision.error_rad = decision.requested.angle_to(&sample.axis);
            }
        }
        Ok(())
    }
}

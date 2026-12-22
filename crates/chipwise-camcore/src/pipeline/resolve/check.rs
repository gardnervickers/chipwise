//! Check located samples and split them into resolved pieces.

use super::*;

struct PrefetchedChecks {
    pose: Option<(Result<PoseReport, PlanError>, PlanWork)>,
    pose_certified: bool,
    sweep: Option<(Result<Option<f64>, PlanError>, PlanWork)>,
}

impl PassResolver<'_, '_, '_> {
    pub(super) fn check(
        &self,
        work: &WorkPass,
        located: Located,
        locator: Option<&Locator<'_>>,
    ) -> Result<Checked, PlanError> {
        let mut located = located;
        self.trace_contacts(work, locator, &mut located)?;
        let mut checked = match (self.has_filters, self.avoids.is_some()) {
            (false, false) => self.check_samples::<false, false>(work, located, locator),
            (true, false) => self.check_samples::<true, false>(work, located, locator),
            (false, true) => self.check_samples::<false, true>(work, located, locator),
            (true, true) => self.check_samples::<true, true>(work, located, locator),
        }?;
        self.rejoin_trim_stations(work, &mut checked)?;
        Ok(checked)
    }

    /// Drop the stations a trim search added inside each kept stretch of a
    /// pass's original lines, so the cut keeps the pattern's vertices plus
    /// the ends of each piece. Every station's chord was checked, and the
    /// line through them sweeps the same space.
    fn rejoin_trim_stations(
        &self,
        work: &WorkPass,
        checked: &mut Checked,
    ) -> Result<(), PlanError> {
        let WorkGeometry::Guide(guide) = &work.geometry else {
            return Ok(());
        };
        if guide.projection != Projection::CheckOnly || !self.densifies_to_trim(work.info.depth) {
            return Ok(());
        }
        let vertices = guide_parameters(guide, self.context.job)?;
        for piece in &mut checked.passes {
            let pass = &mut piece.pass;
            let Some(parameters) = &pass.guide_parameters else {
                continue;
            };
            if pass.off_contact.iter().any(Option::is_some)
                || pass
                    .samples
                    .windows(2)
                    .any(|pair| pair[0].axis != pair[1].axis)
            {
                continue;
            }
            let last = parameters.len() - 1;
            let keep: Vec<bool> = parameters
                .iter()
                .enumerate()
                .map(|(index, parameter)| {
                    index == 0 || index == last || vertices.contains(parameter)
                })
                .collect();
            fn kept<T>(values: &mut Vec<T>, keep: &[bool]) {
                if values.len() == keep.len() {
                    let mut flags = keep.iter();
                    values.retain(|_| *flags.next().expect("one flag per pose"));
                }
            }
            if !pass.curves.is_empty() {
                // One curve of the guide between each pair of kept poses.
                let kept_poses: Vec<_> = (0..keep.len()).filter(|&index| keep[index]).collect();
                pass.curves = kept_poses
                    .windows(2)
                    .map(|pair| {
                        let [a, b] = [pair[0], pair[1]];
                        let (from, to) = (&pass.samples[a], &pass.samples[b]);
                        chart_curve(guide, parameters[a], parameters[b], from, to).unwrap_or(
                            Curve3::Line {
                                from: from.tip,
                                to: to.tip,
                            },
                        )
                    })
                    .collect();
            }
            kept(&mut pass.samples, &keep);
            kept(&mut pass.axis_decisions, &keep);
            kept(&mut pass.off_contact, &keep);
            kept(&mut piece.policy_normals, &keep);
            if let Some(parameters) = &mut pass.guide_parameters {
                kept(parameters, &keep);
            }
        }
        Ok(())
    }

    fn check_samples<const FILTER: bool, const AVOID: bool>(
        &self,
        work: &WorkPass,
        mut located: Located,
        locator: Option<&Locator<'_>>,
    ) -> Result<Checked, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let guide = match &work.geometry {
            WorkGeometry::Guide(guide) => Some(guide),
            WorkGeometry::Explicit(_) => None,
        };
        let check_only = guide.is_some_and(|guide| guide.projection == Projection::CheckOnly);
        let locator = locator.filter(|_| !check_only);
        let requires_contact = FILTER
            && guide.is_some()
            && locator.is_some()
            && !job.selection().containment.is_empty();
        let (mut explicit_projection_rad, explicit_mm) = check_located_axes(
            job,
            env,
            &located.samples,
            located.explicit || (check_only && located.access.is_none()),
        )?;
        if located.explicit || check_only {
            record(
                job,
                &mut located.tolerance,
                ToleranceStage::Orientation,
                Stage::Admissibility,
                located.samples.first().map(|sample| sample.tip),
                explicit_mm.max(work.orientation_mm),
            )?;
        }
        let at_planar_level = || {
            job.chart
                .lift(Point2::ZERO, work.info.depth)
                .is_ok_and(|level| {
                    located.samples.iter().all(|sample| {
                        (sample.tip - level.point).dot(level.normal.get()).abs()
                            <= env.tolerance.share(ToleranceStage::Contact)
                    })
                })
        };
        // Accessibility changes are indexed by the located samples, which
        // fixture trimming would rebuild.
        let trim_fixtures = !self.trim_fixtures.is_empty()
            && located.access.is_none()
            && located
                .samples
                .windows(2)
                .all(|pair| pair[0].axis == pair[1].axis)
            && (located.explicit
                || check_only
                || (!FILTER && !job.policy.needs_contact() && at_planar_level()));
        let trim = if trim_fixtures {
            self.trim_fixtures.clip(self.context, work, &mut located)?
        } else {
            fixtures::TrimResult::default()
        };
        // The pass lies wholly outside the selection only where each of its
        // samples is measured outside it and nothing else split or shortened
        // it: no fixture, contact, orientation or accessibility break.
        let sample_count = located.samples.len();
        let unbroken = sample_count > 0
            && trim.leftovers.is_empty()
            && trim.before.is_none()
            && trim.after.is_none()
            && work.split_before.is_none()
            && work.split_after.is_none()
            && located.access.is_none()
            && (located.splits.iter().all(Option::is_none) || self.outside_slope_band(&located)?);
        let mut measured_out = 0;
        let mut pieces = Pieces::new(
            work.info,
            located.guide_parameters.is_some(),
            trim.before.or(work.split_before),
            self.selection_min_length(),
        );
        let orientation_certified =
            (located.tolerance.used(ToleranceStage::Orientation) - work.orientation_mm).max(0.0);
        let fixed_path = matches!(
            job.collision_response,
            crate::pipeline::CollisionResponse::Fail
        ) && work.split_before.is_none()
            && work.split_after.is_none()
            && located.splits.iter().all(Option::is_none)
            && located.samples.first().is_some_and(|first| {
                located
                    .samples
                    .iter()
                    .all(|sample| sample.axis == first.axis)
            });
        let fixed_poses = fixed_path && located.explicit;
        let path_axis = located
            .samples
            .first()
            .map_or(Unit3::Z, |sample| sample.axis);
        // Retained floors are checked independently for every original pose
        // and curve. They do not invalidate a fixed-scene planar certificate.
        let only_retained_flats = self.avoids.is_some_and(|avoid| avoid.only_retained_flats());
        let planar_guide =
            if fixed_path && check_only && ((!FILTER && !AVOID) || only_retained_flats) {
                self.planar_clearance.for_path(env, &located.samples)
            } else {
                None
            };
        let mut open_probes_clear = self.checker.open_probe_checker(path_axis);
        let mut unresolved_policy = None;
        let mut clearance_anchor: Option<PoseMargins> = None;
        // On open meshes the endpoint-margin shortcut is unavailable.
        // An unmodified fixed-axis sweep can prove both of its endpoint
        // poses using the same clearance and gouge limits.
        let certify_endpoints = check_only
            && !self.reuse_clearance_margins
            && !AVOID
            && located.access.is_none()
            && located
                .samples
                .windows(2)
                .all(|pair| pair[0].axis == pair[1].axis);
        let mut prefetched = guide
            .filter(|_| {
                planar_guide.is_none()
                    && check_only
                    && matches!(
                        job.collision_response,
                        CollisionResponse::Fail | CollisionResponse::Trim
                    )
                    && located.samples.len() >= 8
                    && (certify_endpoints || rayon::current_num_threads() > 1)
            })
            .map(|guide| self.prefetch_checks(&located, guide, certify_endpoints))
            .unwrap_or_default()
            .into_iter();
        let mut previous_index = None;
        let bounded = if fixed_poses && !FILTER && !AVOID {
            self.bound_explicit_path(&located.samples)?
        } else {
            Vec::new()
        };
        let mut cut_chords = (fixed_poses
            && located
                .samples
                .iter()
                .skip(1)
                .any(|sample| sample.kind == MoveKind::Link))
        .then(HashSet::new);
        let mut access = located.access.take();
        let mut ledger = Ledger::default();
        let mut last_located: Option<Point3> = None;
        let gouge_tolerance = env.tolerance.total();
        for (i, mut sample) in located.samples.into_iter().enumerate() {
            let prefetched = prefetched.next();
            let located_tip = sample.tip;
            let located_axis = sample.axis;
            let incoming_mm = last_located
                .replace(located_tip)
                .map_or(0.0, |previous| previous.distance(located_tip));
            let note = |action, blame, tilt_rad, lift_mm| Note {
                sample: i,
                action,
                blame,
                tip: located_tip,
                incoming_mm,
                tilt_rad,
                lift_mm,
            };
            env.cancellation.check(&job.op, Stage::Clearance)?;
            if let Some(interval) = i.checked_sub(1)
                && let Some(reason) = located.splits[interval]
            {
                if let SplitReason::Trim(cause) = reason {
                    pieces.trimmed.uncertain_tracks += 1;
                    pieces.trimmed.first_uncertain_track.get_or_insert((
                        work.info.id,
                        interval,
                        cause,
                    ));
                }
                let contact = matches!(
                    reason,
                    SplitReason::ContactTransition { .. } | SplitReason::ContactUnresolved
                );
                pieces.split_at(reason, contact.then_some(interval));
            }
            if let Some(reason) = access.as_ref().and_then(|changes| changes.skipped[i]) {
                pieces.split(SplitReason::Accessibility { reason });
                continue;
            }
            let graph_changed = access.as_ref().is_some_and(|changes| changes.changed[i]);
            if !graph_changed
                && sample.kind == MoveKind::Link
                && sample.feed != Feed::Rapid
                && pieces.before.is_none()
                && !pieces.last_recovered
                && let Some(cuts) = &cut_chords
                && let Some(previous) = pieces.samples.last()
                && let Some(key) = fixed_cut_chord(previous, &sample)
                && cuts.contains(&key)
            {
                // The earlier unchanged cut checked both endpoints and this
                // entire fixed-axis line against the same scene. The linker
                // separately checks the remaining stock and execution order.
                pieces.retain_curve(None, sample.tip);
                pieces.samples.push(sample);
                pieces.off_contact.push(None);
                pieces.last_clearance_margin = f64::NEG_INFINITY;
                continue;
            }
            // A fixed-scene certificate says nothing about the machine.
            let certified = !graph_changed
                && bounded.get(i.max(1) - 1) == Some(&true)
                && self.machine_pose(&sample).is_none()
                && pieces
                    .samples
                    .last()
                    .is_none_or(|previous| self.machine_chord(previous, &sample).is_none());
            if certified {
                // A continuous certificate includes the endpoints. Retain
                // the input chords for the separate remaining-stock checks.
                if let Some(previous) = pieces.samples.last() {
                    if previous.tip == sample.tip {
                        continue;
                    }
                    if sample.kind.is_cutting()
                        && let Some(cuts) = &mut cut_chords
                        && let Some(key) = fixed_cut_chord(previous, &sample)
                    {
                        cuts.insert(key);
                    }
                    pieces.retain_curve(None, sample.tip);
                }
                pieces.samples.push(sample);
                pieces.off_contact.push(None);
                pieces.last_clearance_margin = f64::NEG_INFINITY;
                continue;
            }
            let guide_s = located.guide_parameters.as_ref().map(|s| s[i]);
            let incoming_s = i
                .checked_sub(1)
                .and_then(|j| located.guide_parameters.as_ref().map(|s| s[j]));
            if let (Some(guide), Some(s)) = (guide, guide_s)
                && let Some(intent) = &guide.intent
                && let Some(source) = guide
                    .field
                    .source_at(incoming_s.map_or(s, |a| a.midpoint(s)) - guide.original_start)
                && let Some(intent) = intent.get(source)
            {
                sample.kind = intent.kind.unwrap_or(work.info.kind);
                sample.feed = intent
                    .feed
                    .unwrap_or_else(|| job.feeds.for_kind(sample.kind));
            }
            // A locate miss leaves the tip at the search floor. Split before
            // clearance recovery so no cutting chord reaches that floor.
            if requires_contact && sample.tag.source.is_empty() {
                pieces.split(SplitReason::OffTarget);
                continue;
            }
            if AVOID
                && !located.explicit
                && sample.contact.is_some()
                && let [face] = sample.tag.source.as_slice()
                && self
                    .avoids
                    .is_some_and(|zones| zones.protects_contact(FaceId(*face)))
            {
                pieces.split(SplitReason::Avoid);
                continue;
            }
            let tip_only = FILTER && (check_only || (located.explicit && sample.contact.is_none()));
            if FILTER
                && let Some(excluded) =
                    self.excluded(&sample, work.info.depth, tip_only, located.explicit)
            {
                measured_out += usize::from(excluded.measured);
                pieces.split(excluded.reason);
                continue;
            }
            let previous_axis = pieces.samples.last().map(|previous| previous.axis);
            let mut normal = located.policy_normals.get(i).copied().flatten();
            let query = policy_point(work, job, guide_s, &sample, previous_axis, normal)?;
            let point = query.map(|(point, _)| point);
            let projection = query.map_or(GuideCast::ToolAxis, |(_, projection)| projection);
            let mut axis_request = None;
            let mut decision = None;
            if let Some(point) = point {
                // The saved witness was located with this very axis. Test the
                // emitted pose against that request, including at branch boundaries.
                let selected = select(
                    job,
                    env,
                    point.guide,
                    request(job, env, &point)?,
                    graph_changed.then_some(sample.axis),
                )?;
                let request = selected.request;
                let mut actual = selected.decision;
                let residual = displacement(
                    env.assembly.reach(),
                    sample.axis.angle_to(&actual.final_axis),
                );
                let exact_mm = if request.freedom == AxisFreedom::Exact {
                    displacement(
                        env.assembly.reach(),
                        sample.axis.angle_to(&actual.requested),
                    )
                } else {
                    0.0
                };
                let share = env.tolerance.share(ToleranceStage::Orientation);
                if exact_mm > share {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::Admissibility,
                        Some(sample.tip),
                        PlanErrorKind::UnreachableOrientation {
                            error_rad: sample.axis.angle_to(&actual.requested),
                        },
                        "The located chord exceeds the allowance for an exact policy axis.",
                    ));
                }
                if job.policy.needs_contact() && !job.policy.controls_contact(env.assembly.cutter())
                {
                    let certified = orientation_certified;
                    if certified + (residual + selected.exact_mm).max(work.orientation_mm) > share {
                        if locator.is_some()
                            && job.policy.needs_contact_normal()
                            && request.freedom == AxisFreedom::Flexible
                        {
                            if pieces.before != Some(SplitReason::PolicyDiscontinuity)
                                || !pieces.samples.is_empty()
                            {
                                stats::record(|work| work.policy_splits += 1);
                            }
                            pieces.split(SplitReason::PolicyDiscontinuity);
                            unresolved_policy.get_or_insert(point.guide);
                            continue;
                        }
                        return Err(orientation_budget_error(job, sample.tip));
                    }
                    record(
                        job,
                        &mut located.tolerance,
                        ToleranceStage::Orientation,
                        Stage::Admissibility,
                        Some(sample.tip),
                        certified + residual + selected.exact_mm,
                    )?;
                }
                explicit_projection_rad = explicit_projection_rad.max(selected.machine_error_rad);
                actual.final_axis = sample.axis;
                actual.error_rad = actual.requested.angle_to(&sample.axis);
                axis_request = Some(request);
                decision = Some(actual);
            }
            let from_parameter = pieces
                .guide_parameters
                .as_ref()
                .and_then(|s| s.last().copied());
            let incoming_curve = |previous: &PoseSample, sample: &PoseSample| {
                if check_only {
                    guide
                        .zip(guide_s)
                        .zip(from_parameter)
                        .and_then(|((guide, to), from)| {
                            chart_curve(guide, from, to, previous, sample)
                        })
                } else {
                    None
                }
            };
            // A planar proof for the complete fixed-axis chord also covers
            // its arriving pose. Keep the original fallback for any
            // changed axis, recovered state or undecidable chord.
            let guide_certified = !graph_changed
                && planar_guide.as_ref().is_some_and(|level| {
                    let previous = pieces.samples.last().unwrap_or(&sample);
                    if pieces.last_recovered
                        || previous.axis != path_axis
                        || sample.axis != path_axis
                    {
                        return false;
                    }
                    let curve = incoming_curve(previous, &sample).unwrap_or(Curve3::Line {
                        from: previous.tip,
                        to: sample.tip,
                    });
                    level.curve_clear(curve).is_some_and(|(midpoint, travel)| {
                        !level.has_open_boundary || open_probes_clear(midpoint, travel)
                    })
                });
            let (prefetched_pose, prefetched_sweep, pose_certified) = prefetched
                .map_or((None, None, false), |checks| {
                    (checks.pose, checks.sweep, checks.pose_certified)
                });
            let avoid = if AVOID {
                self.avoid_pose(&sample, Stage::Clearance)?
            } else {
                None
            };
            if let Some(hit) = avoid.filter(|hit| hit.retained_flat) {
                return Err(hit.error(job, Stage::Clearance, Some(work.info.id)));
            }
            if avoid.is_some_and(|hit| hit.trim_pass) {
                pieces.split(SplitReason::Avoid);
                continue;
            }
            let mut lift = None;
            let mut recovered = false;
            let mut incoming_contact = None;
            let (mut clearance_margin, report) =
                if guide_certified || (pose_certified && !graph_changed) {
                    // The planar proof supplies no endpoint margin for another chord.
                    (f64::NEG_INFINITY, None)
                } else {
                    match clearance_anchor
                        .filter(|_| avoid.is_none())
                        .and_then(|anchor| anchor.clear_at(pose(&sample), env))
                    {
                        Some(margin) => (margin, None),
                        None => {
                            let report = if let Some((result, work)) = prefetched_pose {
                                stats::record(|total| total.merge(work));
                                result?
                            } else {
                                self.pose_report(&sample, Stage::Clearance)?
                            };
                            if self.reuse_clearance_margins && self.pose_clear(&report) {
                                clearance_anchor = Some(PoseMargins {
                                    pose: pose(&sample),
                                    clearance: report.clearance.lower_bound,
                                    gouge: report.gouge.lower_bound,
                                });
                            }
                            (report.clearance.lower_bound, Some(report))
                        }
                    }
                };
            let machine = self.machine_pose(&sample);
            let report = match report {
                None if machine.is_some() => Some(self.pose_report(&sample, Stage::Clearance)?),
                report => report,
            };
            if let Some(report) = report.as_ref().filter(|report| {
                let witnessed = report.clearance.min_margin < 0.0
                    || report.gouge.min_distance < -gouge_tolerance
                    || machine.is_some();
                let defer = self.preview_cuts
                    && sample.kind.is_cutting()
                    && witnessed
                    && machine.as_ref().is_none_or(confirmed_body_collision);
                avoid.is_some() || !defer && (machine.is_some() || !self.pose_clear(report))
            }) {
                // A pose between two contact gaps cannot contribute a
                // cutting chord. Ignore setup fixture blockage there.
                if trim_fixtures
                    && avoid.is_none()
                    && machine.is_none()
                    && i.checked_sub(1).is_none_or(|j| located.splits[j].is_some())
                    && located.splits.get(i).is_none_or(Option::is_some)
                    && report.gouge.lower_bound >= -env.tolerance.total()
                    && report.clearance.per_obstacle.iter().all(|body| {
                        body.obstacle_kind == ObstacleKind::Fixture || body.lower_bound >= 0.0
                    })
                {
                    continue;
                }
                let reason = if avoid.is_some() {
                    SplitReason::Avoid
                } else {
                    SplitReason::PoseCollision
                };
                if let Some(outcome) = self.recover(Recovery {
                    pass_id: work.info.id,
                    avoid,
                    machine: machine.as_ref(),
                    accept: &|candidate| {
                        !FILTER
                            || self
                                .selection_reason(
                                    candidate,
                                    work.info.depth,
                                    tip_only,
                                    located.explicit,
                                )
                                .is_none()
                    },
                    locator,
                    sample: &sample,
                    point,
                    projection,
                    request: axis_request,
                    decision,
                    previous: pieces.samples.last().map(|sample| Previous {
                        sample,
                        contact_guide: pieces.last_contact_guide,
                    }),
                    report,
                })? {
                    sample = outcome.sample;
                    normal = outcome.policy_normal;
                    decision = outcome.decision;
                    lift = outcome.lift;
                    incoming_contact = outcome.incoming_contact;
                    if outcome.split_before {
                        pieces.split(if reason == SplitReason::Avoid {
                            reason
                        } else {
                            SplitReason::SweepCollision
                        });
                    }
                    explicit_projection_rad =
                        explicit_projection_rad.max(outcome.machine_error_rad);
                    recovered = true;
                    clearance_margin = f64::NEG_INFINITY;
                    ledger.note(
                        work.info.id,
                        note(
                            if lift.is_some() {
                                AvoidanceAction::Lifted
                            } else {
                                AvoidanceAction::Tilted
                            },
                            Blame::at_pose(
                                avoid.is_some(),
                                report,
                                machine.as_ref(),
                                gouge_tolerance,
                            ),
                            located_axis.angle_to(&sample.axis),
                            lift.unwrap_or(0.0),
                        ),
                    );
                } else {
                    ledger.note(
                        work.info.id,
                        note(
                            AvoidanceAction::Trimmed,
                            Blame::at_pose(
                                avoid.is_some(),
                                report,
                                machine.as_ref(),
                                gouge_tolerance,
                            ),
                            0.0,
                            0.0,
                        ),
                    );
                    pieces.split(reason);
                    continue;
                }
            }
            if let (Some(access), Some(options), Some(point), Some(previous), Some(from)) = (
                &mut access,
                job.policy.accessible_options(),
                point,
                pieces.samples.last(),
                pieces
                    .guide_parameters
                    .as_ref()
                    .and_then(|s| s.last().copied()),
            ) && !options.can_turn(
                previous.axis,
                sample.axis,
                point.guide_parameter - from,
                previous.tip.distance(sample.tip),
            ) {
                pieces.split(access.refuse_edge(
                    work.info.id,
                    i,
                    point,
                    AccessRefusalReason::RateLimit,
                ));
            }
            if let Some(previous) = pieces.samples.last() {
                let modified = recovered || graph_changed || pieces.last_recovered;
                let curve = incoming_curve(previous, &sample);
                if curve.is_none() && previous.tip == sample.tip && previous.axis == sample.axis {
                    continue;
                }
                let chord;
                let circular;
                let motion: &dyn PoseCurve = if let Some(curve) = curve {
                    circular = FixedAxisCurve::new(curve, sample.axis);
                    &circular
                } else {
                    chord = linear_move(job, env, Stage::Clearance, pose(previous), pose(&sample))?;
                    &chord
                };
                let clearance_certified =
                    if !guide_certified && self.reuse_clearance_margins && !modified {
                        stats::record(|work| work.bounded_path_checks += 1);
                        endpoint_clearance(
                            pieces.last_clearance_margin,
                            clearance_margin,
                            motion.displacement_bound(0.0, 1.0),
                            self.context.sweep.required_margin,
                        )
                    } else {
                        false
                    };
                // A prefetched result includes the clearance check for the
                // original chord. Reuse it only when that check is needed.
                let adjacent = previous_index == i.checked_sub(1) && !modified;
                let certified = adjacent && located.certified_chords.binary_search(&i).is_ok();
                let blocked = if guide_certified && !modified {
                    stats::record(|work| work.planar_path_chords += 1);
                    None
                } else if certified {
                    None
                } else if !clearance_certified
                    && adjacent
                    && let Some((result, work)) = prefetched_sweep
                {
                    stats::record(|total| total.merge(work));
                    result?
                } else {
                    self.check_sweep(
                        motion,
                        previous,
                        &sample,
                        modified,
                        located.explicit || check_only,
                        clearance_certified,
                    )?
                };
                let avoid = if AVOID {
                    self.avoid_sweep(motion, Stage::Clearance)?
                } else {
                    None
                };
                let machine_chord = if blocked.is_none() && avoid.is_none() {
                    self.machine_chord(previous, &sample)
                } else {
                    None
                };
                // The preview checks fixed and machine collisions on the
                // emitted cutting curves, after linking and reordering.
                let preview_cut = self.preview_cuts && sample.kind.is_cutting();
                if let Some(hit) =
                    machine_chord.filter(|hit| !preview_cut || !confirmed_body_collision(hit))
                {
                    if let (Some(access), Some(point)) = (&mut access, point) {
                        pieces.split(access.refuse_edge(
                            work.info.id,
                            i,
                            point,
                            AccessRefusalReason::NoAccess,
                        ));
                    } else {
                        let blame = Blame::machine(&hit);
                        crate::pipeline::collision::machine_collision(job, hit)?;
                        ledger.note(
                            work.info.id,
                            note(AvoidanceAction::Trimmed, blame, 0.0, 0.0),
                        );
                        pieces.split(SplitReason::SweepCollision);
                    }
                } else if let Some(hit) = avoid {
                    if hit.retained_flat
                        || !hit.trim_pass && !crate::pipeline::collision::trims(job)
                    {
                        return Err(hit.error(job, Stage::Clearance, Some(work.info.id)));
                    }
                    pieces.split(SplitReason::Avoid);
                } else if let Some(s) = blocked.filter(|_| !preview_cut) {
                    if let (Some(access), Some(point)) = (&mut access, point) {
                        pieces.split(access.refuse_edge(
                            work.info.id,
                            i,
                            point,
                            AccessRefusalReason::NoAccess,
                        ));
                    } else {
                        collision(
                            job,
                            motion.pose(s).tip,
                            "A cutting chord could not be certified clear.",
                        )?;
                        ledger.note(
                            work.info.id,
                            note(AvoidanceAction::Trimmed, Blame::default(), 0.0, 0.0),
                        );
                        pieces.split(SplitReason::SweepCollision);
                    }
                } else if FILTER
                    && !certified
                    && let Some(reason) = self.selection_chord(
                        motion,
                        work.info.depth,
                        tip_only && previous.contact.is_none(),
                    )
                {
                    pieces.split(reason);
                } else if let Some(bound) = incoming_contact {
                    located.tolerance.merge(&bound);
                } else if (pieces.last_recovered || graph_changed)
                    && !recovered
                    && let (Some(locator), Some(prior), Some(point)) =
                        (locator, pieces.last_contact_guide, point)
                {
                    let bound = self.recheck_contact_chord(
                        locator,
                        [
                            prior,
                            contact_floor(job, env, &point, sample.axis, projection)?,
                        ],
                        [previous, &sample],
                        Stage::Clearance,
                    )?;
                    if let Some(bound) = bound {
                        located.tolerance.merge(&bound);
                    } else {
                        if let Some(access) = &mut access {
                            pieces.split(access.refuse_edge(
                                work.info.id,
                                i,
                                point,
                                AccessRefusalReason::NoAccess,
                            ));
                        } else {
                            collision(
                                job,
                                motion.pose(0.5).tip,
                                "The outgoing tilted cutting chord exceeds or could not certify the contact allowance.",
                            )?;
                            ledger.note(
                                work.info.id,
                                note(AvoidanceAction::Trimmed, Blame::default(), 0.0, 0.0),
                            );
                            pieces.split(SplitReason::SweepCollision);
                        }
                    }
                } else if sample.kind.is_cutting()
                    && !modified
                    && curve.is_none()
                    && pieces.before.is_none()
                    && let Some(cuts) = &mut cut_chords
                    && let Some(key) = fixed_cut_chord(previous, &sample)
                {
                    cuts.insert(key);
                }
                pieces.retain_curve(curve, sample.tip);
            }
            let contact_guide = query
                .filter(|_| lift.is_none())
                .map(|(point, projection)| contact_floor(job, env, &point, sample.axis, projection))
                .transpose()?;
            pieces.samples.push(sample);
            previous_index = Some(i);
            if self.keep_policy_normals && !located.policy_normals.is_empty() {
                pieces.policy_normals.push(normal);
            }
            if let Some(decision) = decision {
                pieces.decisions.push(decision);
            }
            pieces.off_contact.push(lift);
            pieces.last_recovered = recovered || graph_changed;
            pieces.last_clearance_margin = clearance_margin;
            pieces.last_contact_guide = contact_guide;
            if let (Some(piece), Some(original)) =
                (&mut pieces.guide_parameters, &located.guide_parameters)
            {
                piece.push(original[i]);
            }
        }
        pieces.finish(trim.after.or(work.split_after));
        if pieces.passes.is_empty()
            && let Some(at) = unresolved_policy
        {
            return Err(orientation_budget_error(job, at));
        }
        Ok(Checked {
            outside_selection: unbroken && measured_out == sample_count && pieces.passes.is_empty(),
            trimmed: pieces.trimmed,
            passes: pieces.passes,
            tolerance: located.tolerance,
            explicit_projection_rad,
            fixture_leftovers: trim.leftovers,
            avoidance: ledger.finish(),
            trim_fixtures_after_selection: false,
            access_refusals: access.map_or_else(Vec::new, |mut changes| {
                changes.refusals.sort_by_key(|refusal| refusal.sample);
                changes.refusals
            }),
        })
    }

    fn prefetched_pose(
        &self,
        sample: &PoseSample,
        report: Result<PoseReport, chipwise_contact::ContactError>,
        measure: bool,
    ) -> (Result<PoseReport, PlanError>, PlanWork) {
        (
            report.map_err(|error| {
                PlanError::contact(
                    &self.context.job.op,
                    Stage::Clearance,
                    Some(sample.tip),
                    error,
                )
            }),
            PlanWork {
                pose_clearance_checks: usize::from(measure),
                pose_gouge_checks: usize::from(measure),
                ..PlanWork::default()
            },
        )
    }

    // Fail and Trim preserve each accepted pose. Selection and avoid
    // predicates still run in order. Consume cached chords only when both
    // poses are adjacent in the current piece after trimming.
    fn prefetch_checks(
        &self,
        located: &Located,
        guide: &WorkGuide,
        certify_endpoints: bool,
    ) -> Vec<PrefetchedChecks> {
        let ResolveCtx { job, env, sweep } = self.context;
        let parameters = located.guide_parameters.as_deref().unwrap_or_default();
        let measure = stats::enabled();
        const PACKET: usize = 16;
        let canceled = || env.cancellation.check(&job.op, Stage::Clearance).is_err();
        let mut results: Vec<_> = located
            .samples
            .iter()
            .map(|_| PrefetchedChecks {
                pose: None,
                pose_certified: false,
                sweep: None,
            })
            .collect();
        let mut poses = Vec::with_capacity(PACKET);
        let mut prefetch_poses = |results: &mut [PrefetchedChecks]| {
            let mut indices = Vec::with_capacity(PACKET);
            for (packet, checks) in results.chunks_mut(PACKET).enumerate() {
                if canceled() {
                    return false;
                }
                poses.clear();
                indices.clear();
                for (i, check) in checks.iter().enumerate() {
                    if !check.pose_certified {
                        indices.push(i);
                        poses.push(pose(&located.samples[packet * PACKET + i]));
                    }
                }
                for (&i, report) in indices.iter().zip(self.checker.pose_report_batch(&poses)) {
                    checks[i].pose = Some(self.prefetched_pose(
                        &located.samples[packet * PACKET + i],
                        report,
                        measure,
                    ));
                }
            }
            true
        };
        if !certify_endpoints && !prefetch_poses(&mut results) {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for (i, to) in located.samples.iter().enumerate().skip(1) {
            let prior = i - 1;
            if located.certified_chords.binary_search(&i).is_ok() {
                if certify_endpoints {
                    results[prior].pose_certified = true;
                    results[i].pose_certified = true;
                }
                continue;
            }
            results[i].sweep = (|| {
                if canceled()
                    || located.splits[prior].is_some()
                    || results[i].pose.as_ref().is_some_and(|(report, _)| {
                        !report.as_ref().is_ok_and(|report| self.pose_clear(report))
                    })
                {
                    return None;
                }
                let from = &located.samples[prior];
                let curve = parameters
                    .get(prior)
                    .zip(parameters.get(i))
                    .and_then(|(&a, &b)| chart_curve(guide, a, b, from, to));
                if curve.is_none() && from.tip == to.tip && from.axis == to.axis {
                    return None;
                }
                let motion = match curve {
                    Some(curve) => KnownMotion::Fixed(FixedAxisCurve::new(curve, to.axis)),
                    None => match linear_move(job, env, Stage::Clearance, pose(from), pose(to)) {
                        Ok(motion) => KnownMotion::Linear(motion),
                        Err(error) => return Some((Err(error), PlanWork::default())),
                    },
                };
                if self
                    .checker
                    .sweep_bounds_clear(motion.curve(), env.tolerance.total())
                {
                    return Some((
                        Ok(None),
                        PlanWork {
                            bounded_path_checks: usize::from(measure),
                            ..PlanWork::default()
                        },
                    ));
                }
                pending.push((i, motion));
                None
            })();
        }
        for packet in pending.chunks(PACKET) {
            if canceled() {
                return Vec::new();
            }
            let curves: Vec<_> = packet.iter().map(|(_, motion)| motion.curve()).collect();
            // Match check_sweep: record evaluations from completed queries,
            // and check cutting gouge only once assembly clearance succeeds.
            let checked = scene_sweeps(
                env.scene,
                env.assembly,
                &curves,
                sweep,
                env.tolerance.total(),
            );
            for (&(i, _), (result, work)) in packet.iter().zip(checked) {
                if certify_endpoints && matches!(result, Ok(None)) {
                    results[i - 1].pose_certified = true;
                    results[i].pose_certified = true;
                }
                let error = |error| {
                    PlanError::contact(
                        &job.op,
                        Stage::Clearance,
                        Some(located.samples[i].tip),
                        error,
                    )
                };
                results[i].sweep = Some((
                    result
                        .map(|block| block.map(|b| b.parameter()))
                        .map_err(error),
                    if measure { work } else { PlanWork::default() },
                ));
            }
        }
        if certify_endpoints && !prefetch_poses(&mut results) {
            return Vec::new();
        }
        results
    }
}

fn endpoint_clearance(a: f64, b: f64, travel: f64, required_margin: f64) -> bool {
    // A closed obstacle's signed clearance can decrease by at most the
    // assembly's material-point travel. Combine the two one-sided bounds
    // in the same way as the adaptive sweep.
    if !travel.is_finite() || a.is_nan() || b.is_nan() {
        return false;
    }
    if a == f64::INFINITY || b == f64::INFINITY {
        return true;
    }
    let one_sided = a.max(b) - travel;
    let bound = one_sided.max(a.midpoint(b) - travel / 2.0);
    let pad = 16.0 * f64::EPSILON * a.abs().max(b.abs()).min(f64::MAX).max(travel);
    bound - pad >= required_margin
}

#[derive(Clone, Copy)]
struct PoseMargins {
    pose: ToolPose,
    clearance: f64,
    gouge: f64,
}

impl PoseMargins {
    fn clear_at(self, pose: ToolPose, env: &PlanEnv<'_>) -> Option<f64> {
        let motion = LinearMove::new(self.pose, pose, env.assembly).ok()?;
        let travel = motion.displacement_bound(0.0, 1.0);
        let lower = |margin: f64| {
            let pad = 16.0 * f64::EPSILON * margin.abs().min(f64::MAX).max(travel);
            margin - travel - pad
        };
        let clearance = lower(self.clearance);
        (clearance >= 0.0 && lower(self.gouge) >= -env.tolerance.total()).then_some(clearance)
    }
}

struct Pieces {
    trimmed: SelectionTrim,
    info: PassInfo,
    passes: Vec<CheckedPass>,
    samples: Vec<PoseSample>,
    curves: Vec<Curve3>,
    guide_parameters: Option<Vec<f64>>,
    decisions: Vec<AxisDecision>,
    policy_normals: Vec<Option<Unit3>>,
    off_contact: Vec<Option<f64>>,
    last_recovered: bool,
    last_contact_guide: Option<(Point3, GuideCast)>,
    last_clearance_margin: f64,
    before: Option<SplitReason>,
    contact_before: Option<usize>,
    min_length: f64,
}

impl Pieces {
    fn new(info: PassInfo, guided: bool, before: Option<SplitReason>, min_length: f64) -> Self {
        Self {
            trimmed: SelectionTrim::default(),
            info,
            passes: Vec::new(),
            samples: Vec::new(),
            curves: Vec::new(),
            guide_parameters: guided.then(Vec::new),
            decisions: Vec::new(),
            policy_normals: Vec::new(),
            off_contact: Vec::new(),
            last_recovered: false,
            last_contact_guide: None,
            last_clearance_margin: f64::NEG_INFINITY,
            before,
            contact_before: None,
            min_length,
        }
    }

    fn retain_curve(&mut self, curve: Option<Curve3>, tip: Point3) {
        let Some(previous) = self.samples.last() else {
            return;
        };
        if let Some(curve) = curve {
            if self.curves.is_empty() {
                self.curves
                    .extend(self.samples.windows(2).map(|pair| Curve3::Line {
                        from: pair[0].tip,
                        to: pair[1].tip,
                    }));
            }
            self.curves.push(curve);
        } else if !self.curves.is_empty() {
            self.curves.push(Curve3::Line {
                from: previous.tip,
                to: tip,
            });
        }
    }

    fn split(&mut self, reason: SplitReason) {
        self.split_at(reason, None);
    }

    fn split_at(&mut self, reason: SplitReason, contact: Option<usize>) {
        match reason {
            SplitReason::OutsideContainment => self.trimmed.boundary += 1,
            SplitReason::Avoid => self.trimmed.avoid += 1,
            SplitReason::OffTarget => self.trimmed.faces += 1,
            SplitReason::HeightLimit => self.trimmed.height += 1,
            SplitReason::SlopeLimit => self.trimmed.slope += 1,
            _ => {}
        }
        // A checked singleton between consecutive contact breaks owes no
        // cutting chord. A rejected pose or a discarded short cut is a gap.
        let next = if self.samples.len() == 1 && contact.is_some() {
            self.contact_before.or(contact)
        } else {
            contact
        };
        self.finish_at(Some(reason), contact);
        self.before = Some(reason);
        self.contact_before = next;
    }

    fn finish(&mut self, after: Option<SplitReason>) {
        self.finish_at(after, None);
    }

    fn finish_at(&mut self, after: Option<SplitReason>, contact_after: Option<usize>) {
        let samples = std::mem::take(&mut self.samples);
        let curves = std::mem::take(&mut self.curves);
        let guide_parameters = self.guide_parameters.as_mut().map(std::mem::take);
        let axis_decisions = std::mem::take(&mut self.decisions);
        let policy_normals = std::mem::take(&mut self.policy_normals);
        let mut off_contact = std::mem::take(&mut self.off_contact);
        self.last_recovered = false;
        self.last_contact_guide = None;
        self.last_clearance_margin = f64::NEG_INFINITY;
        if off_contact.iter().all(Option::is_none) {
            off_contact.clear();
        }
        if samples.len() >= 2
            && (self.min_length == 0.0 || piece_length(&samples, &curves) >= self.min_length)
        {
            let mut info = self.info;
            if self.before == Some(SplitReason::FixtureAvoid) {
                info.prepared_entry = false;
            }
            self.passes.push(CheckedPass {
                pass: ResolvedPass {
                    info,
                    samples,
                    curves,
                    guide_parameters,
                    axis_decisions,
                    off_contact,
                    split_before: self.before,
                    split_after: after,
                },
                policy_normals,
                contact_before: self.contact_before,
                contact_after,
            });
        }
    }
}

#[cfg(test)]
mod contact_join_tests {
    use super::*;

    #[test]
    fn contact_adjacency_survives_only_a_checked_pose_without_a_cut() {
        let pose = |x| PoseSample {
            tip: Point3::new(x, 0.0, 0.0),
            axis: Unit3::Z,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            contact: None,
            tag: Default::default(),
        };
        let reason = SplitReason::ContactUnresolved;
        for (middle, rejected_pose, adjacent) in [
            (&[2.25][..], false, true),
            (&[2.25, 2.5][..], false, false), // Omitted cutting chord, below min_length.
            (&[][..], true, false),           // A rejected singleton never earns continuity.
        ] {
            let mut pieces = Pieces::new(PassInfo::cut(0, 0.0), false, None, 1.0);
            pieces.samples.extend([pose(0.0), pose(2.0)]);
            pieces.split_at(reason, Some(12));
            pieces.samples.extend(middle.iter().copied().map(pose));
            if rejected_pose {
                pieces.split(SplitReason::PoseCollision);
            }
            pieces.split_at(reason, Some(13));
            pieces.samples.extend([pose(3.0), pose(5.0)]);
            pieces.finish(None);

            let [first, last] = pieces.passes.as_slice() else {
                panic!("only the two full cuts are owed");
            };
            assert_eq!(first.contact_before, None);
            assert_eq!(last.contact_after, None);
            assert_eq!(first.contact_after == last.contact_before, adjacent);
        }
    }
}

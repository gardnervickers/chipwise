//! Orient prepared passes and locate their contact samples.

use super::*;

// The locator parameterizes the transformed tip floors by arc length. Keep
// the original guide parameterization for policy and pass attribution.
struct SeededGuide {
    path: Polyline3,
    parameters: Vec<(f64, f64)>,
    directions: Vec<Unit3>,
}

impl SeededGuide {
    fn new(guide: &WorkGuide, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<Self, PlanError> {
        let origin = guide.path.points()[0];
        let invalid = |err: chipwise_geom::GeomError| {
            PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::InvalidInput,
                err.to_string(),
            )
        };
        let mut floors = Vec::with_capacity(guide.axes.len());
        let mut directions = Vec::with_capacity(guide.axes.len());
        let mut parameters = Vec::with_capacity(guide.axes.len());
        for (i, axis) in guide.axes.iter().copied().enumerate() {
            let s = guide.path.param_of_vertex(i).map_err(invalid)?;
            let (point, projection) = guide.field.at(job, s)?;
            let (floor, cast) = contact_floor(job, env, &point, axis, projection)?;
            let direction = match cast {
                GuideCast::Direction(direction) => direction,
                _ => axis,
            };
            floors.push(floor);
            directions.push(direction);
            parameters.push((0.0, s));
        }
        let path = Polyline3::new(floors).map_err(invalid)?;
        if path.points().len() < 2 || path.points().len() != parameters.len() {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::InvalidInput,
                "Two consecutive contact guides seed the same tool tip.",
            ));
        }
        for (i, (s, _)) in parameters.iter_mut().enumerate() {
            *s = path.param_of_vertex(i).map_err(invalid)?;
        }
        if parameters.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                Some(origin),
                PlanErrorKind::ToleranceNotAchievable,
                "Contact guide arc lengths are not strictly increasing.",
            ));
        }
        Ok(Self {
            path,
            parameters,
            directions,
        })
    }

    fn guide_parameter(&self, s: f64) -> f64 {
        let i = self.parameters.partition_point(|(tip_s, _)| *tip_s < s);
        let i = i.clamp(1, self.parameters.len() - 1);
        let [(ta, a), (tb, b)] = [self.parameters[i - 1], self.parameters[i]];
        let fraction = ((s - ta) / (tb - ta)).clamp(0.0, 1.0);
        (b - a).mul_add(fraction, a)
    }
}

impl PassResolver<'_, '_, '_> {
    pub(super) fn orient(
        &self,
        prepared: PreparedPass,
        locator: Option<&Locator<'_>>,
    ) -> Result<Vec<WorkPass>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let info = prepared.info;
        match prepared.geometry {
            PreparedGeometry::Guide(guide) => {
                let locator = locator.filter(|_| guide.projection != Projection::CheckOnly);
                let oriented = orient_guide(
                    guide.path,
                    GuideSpec {
                        chart: guide.chart.as_ref(),
                        projection: &guide.projection,
                    },
                    info,
                    job,
                    env,
                    locator,
                    self.normals,
                )?;
                let orientation_mm =
                    oriented.exact_projection_mm + oriented.policy_interpolation_mm;
                let max_projection_rad = oriented.max_projection_rad;
                Ok(oriented
                    .pieces
                    .into_iter()
                    .map(|piece| WorkPass {
                        info,
                        geometry: WorkGeometry::Guide(WorkGuide {
                            path: piece.path,
                            axes: piece.axes,
                            original_start: piece.original_start,
                            field: piece.field,
                            projection: guide.projection.clone(),
                            intent: guide.intent.clone(),
                            certify_sparse: guide.certify_sparse,
                        }),
                        orientation_mm,
                        max_projection_rad,
                        split_before: piece.split_before,
                        split_after: piece.split_after,
                    })
                    .collect())
            }
            PreparedGeometry::Explicit(samples) => Ok(vec![WorkPass {
                info,
                geometry: WorkGeometry::Explicit(samples),
                orientation_mm: 0.0,
                max_projection_rad: 0.0,
                split_before: None,
                split_after: None,
            }]),
        }
    }

    pub(super) fn locate(
        &self,
        mut work: WorkPass,
        locator: Option<&Locator<'_>>,
    ) -> Result<(WorkPass, Located), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        env.cancellation.check(&job.op, Stage::Contact)?;
        let located = match &mut work.geometry {
            WorkGeometry::Explicit(samples) => {
                let samples = std::mem::take(samples);
                Located {
                    splits: vec![None; samples.len().saturating_sub(1)],
                    samples,
                    policy_normals: Vec::new(),
                    guide_parameters: None,
                    certified_chords: Vec::new(),
                    tolerance: ToleranceUse::default(),
                    explicit: true,
                    access: None,
                }
            }
            WorkGeometry::Guide(guide) if guide.projection == Projection::CheckOnly => {
                let (samples, guide_parameters, certified_chords) =
                    self.check_only_samples(guide, work.info)?;
                let mut tolerance = ToleranceUse::default();
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Orientation,
                    Stage::Admissibility,
                    Some(guide.path.points()[0]),
                    work.orientation_mm,
                )?;
                Located {
                    splits: vec![None; samples.len().saturating_sub(1)],
                    samples,
                    policy_normals: Vec::new(),
                    guide_parameters: Some(guide_parameters),
                    certified_chords,
                    tolerance,
                    explicit: false,
                    access: None,
                }
            }
            WorkGeometry::Guide(work_guide) => {
                let WorkGuide {
                    path,
                    axes,
                    original_start,
                    ..
                } = &*work_guide;
                let first = path.points()[0];
                let error = |err| PlanError::contact(&job.op, Stage::Contact, Some(first), err);
                let Some(locator) = locator else {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::Contact,
                        Some(first),
                        PlanErrorKind::InvalidInput,
                        "A cutting guide requires a cutter locator.",
                    ));
                };
                let Some(&first_axis) = axes.first().filter(|_| axes.len() == path.points().len())
                else {
                    return Err(PlanError::new(
                        &job.op,
                        Stage::AxisPolicy,
                        Some(first),
                        PlanErrorKind::InvalidInput,
                        "Supply one tool axis per guide vertex.",
                    ));
                };
                let fixed = axes.iter().all(|axis| *axis == first_axis);
                let seeded = job
                    .policy
                    .controls_contact(env.assembly.cutter())
                    .then(|| SeededGuide::new(work_guide, job, env))
                    .transpose()?;
                let path = seeded.as_ref().map_or(path, |seeded| &seeded.path);
                let first = path.points()[0];
                let directions = match (&seeded, &work_guide.projection) {
                    (None, Projection::PerVertex(_) | Projection::ChartNormal) => {
                        (0..path.points().len())
                            .map(|i| {
                                let s = path.param_of_vertex(i).map_err(|err| {
                                    PlanError::new(
                                        &job.op,
                                        Stage::Contact,
                                        Some(first),
                                        PlanErrorKind::InvalidInput,
                                        err.to_string(),
                                    )
                                })?;
                                match work_guide.cast_at(job, s)? {
                                    GuideCast::Direction(direction) => Ok(direction),
                                    _ => Err(PlanError::new(
                                        &job.op,
                                        Stage::Contact,
                                        Some(first),
                                        PlanErrorKind::InvalidInput,
                                        "Missing guide projection direction.",
                                    )),
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()?
                    }
                    _ => Vec::new(),
                };
                let projection = if let Some(seeded) = &seeded {
                    GuideProjection::PerVertex(&seeded.directions)
                } else {
                    match work_guide.projection {
                        Projection::Fixed(direction) => GuideProjection::Fixed(direction),
                        Projection::PerVertex(_) | Projection::ChartNormal => {
                            GuideProjection::PerVertex(&directions)
                        }
                        _ => GuideProjection::ToolAxis,
                    }
                };
                let constant_direction = match projection {
                    GuideProjection::ToolAxis => fixed.then_some(first_axis),
                    GuideProjection::Fixed(direction) => Some(direction),
                    _ => directions
                        .first()
                        .copied()
                        .filter(|first| directions.iter().all(|d| d == first)),
                };
                // The cast starts clear of the part, which is all the locator
                // meets, measured on the part's own vertices. Its far end is
                // part of every interval's certificate, so a bound from a box
                // of part coordinates, as the stock's is, would sample the
                // same work differently on another mounting.
                let part = env.part.vertices();
                let above = if let Some(direction) = constant_direction {
                    let axis = direction.get();
                    let top = part
                        .iter()
                        .map(|p| (*p - first).dot(axis))
                        .fold(0.0, f64::max);
                    let bottom = path
                        .points()
                        .iter()
                        .map(|p| (*p - first).dot(axis))
                        .fold(0.0, f64::min);
                    top - bottom
                } else {
                    // A support bound for all interpolated directions and all
                    // guide points. Distance from the first point is convex.
                    let radius = part.iter().map(|p| p.distance(first)).fold(0.0, f64::max);
                    let guide_radius = path
                        .points()
                        .iter()
                        .map(|p| p.distance(first))
                        .fold(0.0, f64::max);
                    radius + guide_radius
                };
                let guide = Guide {
                    path,
                    axes: if fixed {
                        GuideAxes::Fixed(first_axis)
                    } else {
                        GuideAxes::PerVertex(axes)
                    },
                    projection,
                    t_min: 0.0,
                    t_max: above
                        + job.clearance_margin
                        + job.allowance
                        + seeded.as_ref().map_or(0.0, |_| env.assembly.reach()),
                };
                let options = AdaptiveOptions {
                    initial_spacing: if self.contact_selection() {
                        selection::CONTACT_SPACING_MM
                    } else {
                        AdaptiveOptions::default().initial_spacing
                    },
                    minimum_step: env.tolerance.share(ToleranceStage::Contact).min(0.001),
                    ..AdaptiveOptions::default()
                };
                let orientation_share = env.tolerance.share(ToleranceStage::Orientation);
                let already_used = work.orientation_mm;
                let mut budget = env.tolerance;
                if already_used > orientation_share || (!fixed && already_used >= orientation_share)
                {
                    return Err(orientation_budget_error(job, first));
                }
                if !fixed && already_used > 0.0 {
                    let mut shares = ToleranceStage::ALL.map(|stage| budget.share(stage));
                    shares[ToleranceStage::Orientation as usize] = orientation_share - already_used;
                    budget = ToleranceBudget::new(budget.total(), shares)
                        .map_err(|_| orientation_budget_error(job, first))?;
                }
                let (path, requested) = self
                    .sample_contact_guide(locator, &guide, &options, &budget)
                    .map_err(error)?;
                if seeded.is_some() {
                    for sample in &path.samples {
                        if !valid_contact(job, env, locator, sample.axis, &sample.contact) {
                            return Err(PlanError::new(
                                &job.op,
                                Stage::Contact,
                                Some(sample.contact.cc_point),
                                PlanErrorKind::ToleranceNotAchievable,
                                "The located contact is outside the active cutter contact zone.",
                            ));
                        }
                    }
                }
                let mut tolerance = ToleranceUse::default();
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Contact,
                    Stage::Contact,
                    Some(first),
                    path.stats.max_chord_deviation,
                )?;
                record(
                    job,
                    &mut tolerance,
                    ToleranceStage::Orientation,
                    Stage::Contact,
                    Some(first),
                    already_used + path.stats.max_orientation_deviation,
                )?;
                let kind = work.info.kind;
                let guide_parameters = Some(
                    path.samples
                        .iter()
                        .map(|sample| {
                            *original_start
                                + seeded
                                    .as_ref()
                                    .map_or(sample.s, |seeded| seeded.guide_parameter(sample.s))
                        })
                        .collect(),
                );
                let policy_normals = if job.policy.needs_contact_normal() && seeded.is_none() {
                    path.samples
                        .iter()
                        .map(|sample| self.normals.at(env.part, sample.axis, &sample.contact))
                        .collect()
                } else {
                    Vec::new()
                };
                // A requested subdivision that exhausted the locator budget
                // is missing scope evidence. Never offer it as a short
                // adaptive transition to the linker.
                let incomplete = |i: usize| {
                    requested
                        .contains(&(path.samples[i].s.to_bits(), path.samples[i + 1].s.to_bits()))
                };
                let splits = path
                    .intervals
                    .iter()
                    .enumerate()
                    .map(|(i, status)| match status {
                        AdaptiveInterval::Certified { .. } => None,
                        AdaptiveInterval::Transition => Some(SplitReason::ContactTransition {
                            height_jump: path.jump_intervals.binary_search(&i).is_ok(),
                        }),
                        AdaptiveInterval::Unresolved if incomplete(i) => {
                            Some(SplitReason::Trim(crate::select::TrackBreak::Unresolved))
                        }
                        AdaptiveInterval::Unresolved => Some(SplitReason::ContactUnresolved),
                    })
                    .collect();
                let samples = path
                    .samples
                    .into_iter()
                    .map(|sample| PoseSample {
                        tip: sample.contact.tip,
                        axis: sample.axis,
                        kind,
                        feed: job.feeds.for_kind(kind),
                        tag: MoveTag {
                            pass: Some(work.info.id),
                            source: sample
                                .contact
                                .triangle
                                .and_then(|tri| env.part.face_of().get(tri as usize))
                                .map_or_else(Vec::new, |id| vec![id.0]),
                            ..MoveTag::default()
                        },
                        contact: witness(&sample.contact),
                    })
                    .collect();
                Located {
                    samples,
                    policy_normals,
                    splits,
                    guide_parameters,
                    certified_chords: Vec::new(),
                    tolerance,
                    explicit: false,
                    access: None,
                }
            }
        };
        Ok((work, located))
    }
}

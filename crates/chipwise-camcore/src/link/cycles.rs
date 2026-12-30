//! Checked fixed-axis cycle approaches, withdrawals and transfers.

use std::sync::atomic::{AtomicUsize, Ordering};

use chipwise_contact::{
    ClearanceChecker, ObstacleKind, PoseCurve, SweepOptions, SweepStatus, ToolPose,
};
use chipwise_geom::{Point3, Unit3, tolerance::ToleranceStage};
use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, Move, MoveKind, Span, Toolpath};

use crate::{
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage, stats, validation_options},
    select::obstacles::AvoidMeshes,
};

use super::{
    StandardLinker,
    check::{
        CURVE_EPS, Checks, LineCertificates, LinkAvoids, Motion, StockCertificates, SupportCache,
    },
    clearance::assembly_radius,
    contact_error,
    stock::{LocalStock, corners},
};

#[derive(Default)]
struct CycleApproaches<'a> {
    local_descent: &'a [f64],
    blocked: Option<&'a mut Vec<(usize, usize, PlanError)>>,
}

impl StandardLinker<'_> {
    /// Link ordered fixed-axis holes using checked R-plane or initial-plane transfers.
    ///
    /// The input targets specify one common initial plane using `HoleTarget::retract`.
    /// The path starts and finishes there. `finish_at`, when supplied, continues in
    /// air to the next fixed-axis pass. Adjacent cycles with compatible geometry
    /// share a span. The plunge sweep also covers the reverse and repeated axial
    /// motions inside that hole, because they retrace poses in the cutting stroke.
    pub fn link_cycles(
        &self,
        axis: Unit3,
        cycles: &[(HoleCycle, HoleTarget)],
        finish_at: Option<Point3>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link_cycle_strokes(
            axis,
            cycles,
            finish_at,
            job,
            env,
            CycleApproaches::default(),
        )
    }

    /// Keep blocked plunges for inspection. Every rapid, transfer and
    /// orientation must still pass the normal linking checks. Each contact
    /// names the final span and hole, including grouped cycle spans.
    pub fn preview_cycles(
        &self,
        axis: Unit3,
        cycles: &[(HoleCycle, HoleTarget)],
        finish_at: Option<Point3>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        blocked: &mut Vec<(usize, usize, PlanError)>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link_cycle_strokes(
            axis,
            cycles,
            finish_at,
            job,
            env,
            CycleApproaches {
                blocked: Some(blocked),
                ..Default::default()
            },
        )
    }

    /// Try a lower R plane at each hole by extending its axial rapid approach.
    /// Each requested descent is measured from the corresponding target's
    /// existing R plane. Keep that plane if the lower approach cannot be
    /// certified. Adjusted holes transfer at the original initial plane.
    #[allow(clippy::too_many_arguments)]
    pub fn link_cycles_with_local_approaches(
        &self,
        axis: Unit3,
        cycles: &[(HoleCycle, HoleTarget)],
        finish_at: Option<Point3>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        local_descent: &[f64],
        blocked: Option<&mut Vec<(usize, usize, PlanError)>>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link_cycle_strokes(
            axis,
            cycles,
            finish_at,
            job,
            env,
            CycleApproaches {
                local_descent,
                blocked,
            },
        )
    }

    fn link_cycle_strokes(
        &self,
        axis: Unit3,
        cycles: &[(HoleCycle, HoleTarget)],
        finish_at: Option<Point3>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        CycleApproaches {
            local_descent,
            mut blocked,
        }: CycleApproaches<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        env.cancellation.check(&job.op, Stage::Linking)?;
        let Some((_, first)) = cycles.first() else {
            return Ok(Vec::new());
        };
        let location = Some(first.top);
        let invalid = |message| {
            PlanError::new(
                &job.op,
                Stage::Linking,
                location,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        if !self.options.valid() || !job.allowance.is_finite() || job.allowance < 0.0 {
            return Err(invalid(
                "Supply valid linking options and a finite, nonnegative allowance.",
            ));
        }
        if !local_descent.is_empty() && local_descent.len() != cycles.len() {
            return Err(invalid("Supply one local approach distance per hole."));
        }
        if env.pose_obstacles.is_some() {
            return Err(invalid("Hole cycles require fixed part-frame obstacles."));
        }
        let error_rad = env.admissible.project(axis).error_rad;
        if !(0.0..=std::f64::consts::PI).contains(&error_rad)
            || 2.0 * env.assembly.reach() * (error_rad / 2.0).sin()
                > env.tolerance.share(ToleranceStage::Orientation)
        {
            return Err(PlanError::new(
                &job.op,
                Stage::Admissibility,
                location,
                PlanErrorKind::UnreachableOrientation { error_rad },
                "The fixed hole axis is outside the setup's reachable orientation.",
            ));
        }
        let initial = return_tip(*first, axis);
        if finish_at.is_some_and(|point| !point.is_finite()) {
            return Err(invalid("The following pass must start at a finite point."));
        }
        for (cycle, hole) in cycles {
            if cycle.kind == CycleKind::FineBore {
                return Err(PlanError::new(
                    &job.op,
                    Stage::Linking,
                    Some(hole.top),
                    PlanErrorKind::InvalidInput,
                    "The axial cycle linker does not support shifted fine-bore withdrawal.",
                ));
            }
            let home = return_tip(*hole, axis);
            let bottom = hole.top - axis.get() * hole.depth;
            let initial_offset = (home - initial).dot(axis.get());
            if !hole.top.is_finite()
                || !hole.depth.is_finite()
                || hole.depth <= 0.0
                || !bottom.is_finite()
                || !hole.retract.is_finite()
                || hole.retract < 0.0
                || !home.is_finite()
                || !initial_offset.is_finite()
                || initial_offset.abs() > CURVE_EPS
            {
                return Err(PlanError::new(
                    &job.op,
                    Stage::Linking,
                    Some(hole.top),
                    PlanErrorKind::InvalidInput,
                    "Supply a finite axial hole cycle with positive depth and a shared initial plane above its R plane.",
                ));
            }
        }

        self.check_stock(job, env)?;
        let stock = env.stock.or(self.stock).ok_or_else(|| {
            invalid("Supply the incoming stock to certify the hole cycle's rapid planes.")
        })?;
        let stock_bounds = stock.material_bounds();
        let support = stock_bounds.map(corners);
        let avoids = AvoidMeshes::for_job(job, env.part, Stage::Linking, env.tolerance.total())?;
        let avoid_scenes = avoids
            .as_ref()
            .map(|meshes| meshes.scenes(job, Stage::Linking, env.scene.backend()))
            .transpose()?;
        let fixed = ClearanceChecker::new(
            env.scene,
            env.assembly,
            SweepOptions {
                tolerance: env.tolerance.total(),
                ..SweepOptions::default()
            },
        )
        .map_err(|e| contact_error(job, location, e))?;
        let checks = Checks {
            proof: None,
            job,
            env,
            options: &self.options,
            // Hole cycles are not resolved chart curves, so check every motion.
            scene_checked: false,
            prepared_contacts: Default::default(),
            fixture_relink: false,
            bands: &env.assembly.bounding_cylinders(),
            stock_support: support.as_slice().as_flattened(),
            support_cache: &SupportCache::default(),
            line_certificates: &LineCertificates::default(),
            material: Default::default(),
            stock_certificates: &StockCertificates::default(),
            cut_track: &super::check::CutTrack::default(),
            live: None,
            virtual_stock: false,
            #[cfg(test)]
            test_fault: self.test_fault,
            fixed: &fixed,
            avoid: avoid_scenes.as_ref().map(LinkAvoids::new),
            machine: Default::default(),
            stock_bounds,
            stock_blank: stock.enclosing_blank(),
            stock: None,
            local_stock: Some(LocalStock::new(stock, true, env.scene.backend())),
            entry_screen: None,
            incoming_stock: Some(stock),
            finish_stock: None,
            count: &AtomicUsize::new(0),
            entry_gouge: std::sync::atomic::AtomicU64::new(f64::NAN.to_bits()),
            entry_held: std::sync::atomic::AtomicBool::new(false),
            boundary_held: std::sync::atomic::AtomicBool::new(false),
            radius: assembly_radius(env.assembly),
            travel_clearance: super::stock::travel_clearance(Some(stock), env.tolerance.total()),
        };

        let approval =
            super::approval::Approval::new(stock, env.assembly, &job.op, &env.cancellation)?;
        let travel_gap = checks.travel_margin(self.options.stock.margin);
        let adjusted = local_descent
            .iter()
            .zip(cycles)
            .map(|(&descent, &(_, hole))| {
                if !descent.is_finite() || descent <= CURVE_EPS || descent >= hole.depth {
                    return Ok(None);
                }
                let top = hole.top - axis.get() * descent;
                let home = return_tip(hole, axis);
                checks.reset_avoid();
                let route = rapid_route(&checks, home, top, home, axis)?;
                let margin = checks.travel_margin(self.options.stock.margin);
                if !approval.station(top, axis, margin) || !approval.route(&route, margin) {
                    return Ok(None);
                }
                let clear = checks
                    .station_air(ToolPose { tip: top, axis }, margin)
                    .and_then(|clear| {
                        if clear {
                            checks.exterior_transfer(&route)
                        } else {
                            Ok(false)
                        }
                    });
                match clear {
                    Ok(true) => Ok(Some(HoleTarget {
                        top,
                        depth: hole.depth - descent,
                        retract: hole.retract + descent,
                    })),
                    Ok(false) => Ok(None),
                    Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => Ok(None),
                    Err(error) => Err(error),
                }
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        let adjusted_at = |index| adjusted.get(index).copied().flatten();

        // A transfer floor keeps moves between holes at or above it: only
        // holes whose R planes already reach it move between them at R.
        // Without one, any checked R-plane transfer is used.
        let reaches_minimum = |top: Point3| {
            self.options
                .clearance
                .cycle_transfer_floor_point
                .is_none_or(|plane| (top - plane).dot(axis.get()) >= -CURVE_EPS)
        };
        let mut near = Vec::with_capacity(cycles.len().saturating_sub(1));
        for (index, pair) in cycles.windows(2).enumerate() {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let from = pair[0].1.top;
            let to = pair[1].1.top;
            near.push(
                adjusted_at(index).is_none()
                    && adjusted_at(index + 1).is_none()
                    && reaches_minimum(from)
                    && reaches_minimum(to)
                    && {
                        let legs = rapid_route(&checks, from, to, from, axis)?;
                        approval.route(&legs, travel_gap) && checks.try_cycle_transfer(&legs)?
                    },
            );
        }
        let mut spans = Vec::new();
        let mut from = initial;
        for (index, &(cycle, spec)) in cycles.iter().enumerate() {
            env.cancellation.check(&job.op, Stage::Linking)?;
            checks.reset_avoid();
            let near_before = index > 0 && near[index - 1];
            let near_after = near.get(index).copied().unwrap_or(false);
            let mut hole = adjusted_at(index).unwrap_or(spec);
            if near_before || near_after {
                hole.retract = 0.0;
            }
            let home = return_tip(hole, axis);
            let route = rapid_route(
                &checks,
                from,
                home,
                if near_before { home } else { initial },
                axis,
            )?;
            let pass = u32::try_from(index).unwrap_or(u32::MAX);
            if !near_before {
                check_route(&checks, &route, home, pass)?;
            }
            let station = ToolPose {
                tip: hole.top,
                axis,
            };
            let approach = rapid_route(&checks, home, hole.top, home, axis)?;
            // The R plane ends a rapid.
            approval.require_station(hole.top, axis, travel_gap)?;
            if !checks.station_air(station, travel_gap)? {
                return Err(checks.error(
                    hole.top,
                    PlanErrorKind::CollisionUnresolved,
                    "The hole's R plane cannot clear incoming stock. Raise the retract plane.",
                ));
            }
            check_route(&checks, &approach, hole.top, pass)?;
            let bottom = hole.top - axis.get() * hole.depth;
            let plunge =
                Motion::line(hole.top, bottom, axis, MoveKind::Plunge).ok_or_else(|| {
                    checks.error(
                        hole.top,
                        PlanErrorKind::InvalidInput,
                        "The hole's tip depth is not representable.",
                    )
                })?;
            let refusal = if !checks.checked(plunge, true, self.options.stock.margin)? {
                let error = checks
                    .avoid_error(pass)
                    .unwrap_or_else(|| plunge_error(&checks, plunge));
                if blocked.is_none()
                    || !matches!(error.kind, PlanErrorKind::HoleFixtureCollision { .. })
                {
                    return Err(error);
                }
                Some(error)
            } else {
                None
            };

            // Only group the straight, equal-level transfers also represented by
            // the inter-operation stock replay. Unequal R levels get explicit legs.
            if route.len() <= 1
                && (home - from).dot(axis.get()).abs() <= 1.0e-12
                && let Some(Span::Cycle {
                    cycle: previous,
                    holes,
                    ..
                }) = spans.last_mut()
                && *previous == cycle
            {
                holes.push(hole);
            } else {
                append_route(&mut spans, axis, route);
                spans.push(Span::Cycle {
                    axis,
                    cycle,
                    holes: vec![hole],
                });
            }
            if let (Some(blocked), Some(error), Some(Span::Cycle { holes, .. })) =
                (blocked.as_deref_mut(), refusal, spans.last())
            {
                blocked.push((spans.len() - 1, holes.len() - 1, error));
            }
            from = home;
        }

        let end = finish_at.unwrap_or_else(|| from + axis.get() * (initial - from).dot(axis.get()));
        let route = rapid_route(&checks, from, end, initial, axis)?;
        checks.reset_avoid();
        check_route(
            &checks,
            &route,
            end,
            u32::try_from(cycles.len() - 1).unwrap_or(u32::MAX),
        )?;
        append_route(&mut spans, axis, route);

        let path = Toolpath {
            op: job.op.clone(),
            tool: job.tool.clone(),
            spans,
            tolerance: Default::default(),
        };
        path.validate(&validation_options(env)).map_err(|errors| {
            let issue = errors.first();
            PlanError::new(
                &job.op,
                Stage::Validation,
                issue.and_then(|error| error.location).or(location),
                PlanErrorKind::Validation,
                issue.map_or_else(|| "Invalid linked hole cycle.".into(), ToString::to_string),
            )
        })?;
        // Stations also cover zero-length arrivals. This last pass checks
        // actual grouped transfers, approaches, non-cutting bands through
        // each plunge, exact returns and every leg of the raised fallback.
        approval.path(
            &path,
            env.assembly,
            env.tolerance,
            travel_gap,
            self.options.stock.margin,
        )?;
        Ok(path.spans)
    }
}

fn plunge_error(checks: &Checks<'_, '_, '_>, plunge: Motion) -> PlanError {
    let bottom = plunge.end().tip;
    let hit = fixture_hit(checks, plunge);
    // The selected axis can line up with a modeled hole even though
    // retained material covers part of its mouth. Name the obstruction
    // only when the rejected sweep actually witnessed it.
    if hit.is_none()
        && matches!(
            checks.obstacle(plunge, true, checks.options.stock.margin),
            Ok(super::LeadObstacle::Part)
        )
    {
        return checks.error(
            bottom,
            PlanErrorKind::HolePartCollision,
            "The cutter would gouge the part. Check the hole opening, depth and tool direction.",
        );
    }
    let mut error = checks.error(
        hit.as_ref().map_or(bottom, |(tip, _, _)| *tip),
        hit.as_ref()
            .map_or(PlanErrorKind::CollisionUnresolved, |(_, kind, _)| kind.clone()),
        "The hole's plunge or withdrawal cannot clear the retained part, fixture or non-cutting assembly. Check the hole axis, cutter diameter and reach.",
    );
    error.assembly_contact = hit.map(|(_, _, contact)| Box::new(contact));
    error
}

/// A hole cycle rapid that cannot clear the scene. When a fixture is what
/// it meets, the error carries that witness, so it is named as the fixture
/// and not guessed from the text.
fn route_error(checks: &Checks<'_, '_, '_>, route: &[Motion], at: Point3) -> PlanError {
    let mut error = checks.error(
        at,
        PlanErrorKind::CollisionUnresolved,
        "A hole cycle rapid cannot clear the part, fixture or incoming stock. Raise the R or initial plane, or change the setup.",
    );
    if let Some((tip, _, contact)) = route.iter().find_map(|&motion| fixture_hit(checks, motion)) {
        error.location = Some(tip);
        error.assembly_contact = Some(Box::new(contact));
    }
    error
}

fn fixture_hit(
    checks: &Checks<'_, '_, '_>,
    plunge: Motion,
) -> Option<(Point3, PlanErrorKind, chipwise_contact::Contact)> {
    // Refusal diagnosis uses a witnessed collision. An unresolved sweep or an
    // incoming-stock failure alone cannot identify a fixture as the cause.
    let options = SweepOptions {
        tolerance: checks.env.tolerance.share(ToleranceStage::Contact),
        ..SweepOptions::default()
    };
    checks.count.fetch_add(1, Ordering::Relaxed);
    let report = checks.fixed.swept_clearance(&plunge.path(), options).ok()?;
    stats::sweep_evaluations(report.evaluations);
    let SweepStatus::Violation { report, s } = report.status else {
        return None;
    };
    let (obstacle, hit) = checks
        .env
        .scene
        .obstacles()
        .zip(report.per_obstacle)
        .filter(|(obstacle, _)| obstacle.kind == ObstacleKind::Fixture)
        .filter_map(|(obstacle, report)| Some((obstacle, report.worst?)))
        .find(|(_, hit)| hit.margin < options.required_margin)?;
    let lift_mm = obstacle.source.bounds().and_then(|bounds| {
        let axis = plunge.axis.get();
        let bottom = plunge.end().tip;
        let top = corners(bounds)
            .iter()
            .map(|point| (*point - bottom).dot(axis))
            .fold(f64::NEG_INFINITY, f64::max);
        let tool_bottom = checks
            .bands
            .iter()
            .map(|band| band.z_low)
            .fold(0.0, f64::min);
        let lift = top - tool_bottom + obstacle.required_clearance + checks.env.tolerance.total();
        (lift.is_finite() && lift > 0.0).then_some(lift)
    });
    Some((
        plunge.path().pose(s).tip,
        PlanErrorKind::HoleFixtureCollision {
            fraction: s,
            bottom: plunge.end().tip,
            fixture: hit.obstacle_name.clone(),
            contact_at: hit.witness_part_point,
            lift_mm,
        },
        hit,
    ))
}

fn return_tip(hole: HoleTarget, axis: Unit3) -> Point3 {
    hole.top + axis.get() * hole.retract
}

fn rapid_route(
    checks: &Checks<'_, '_, '_>,
    from: Point3,
    to: Point3,
    plane: Point3,
    axis: Unit3,
) -> Result<Vec<Motion>, PlanError> {
    let up = axis.get();
    let to_height = (to - from).dot(up);
    let height = (plane - from).dot(up).max(to_height).max(0.0);
    let high_from = from + up * height;
    let high_to = to + up * (height - to_height);
    if !high_from.is_finite() || !high_to.is_finite() {
        return Err(checks.error(
            to,
            PlanErrorKind::InvalidInput,
            "The rapid path between hole planes is not representable.",
        ));
    }
    Ok([(from, high_from), (high_from, high_to), (high_to, to)]
        .into_iter()
        .filter(|(a, b)| a.distance(*b) > CURVE_EPS)
        .filter_map(|(a, b)| Motion::line(a, b, axis, MoveKind::Rapid))
        .collect())
}

fn check_route(
    checks: &Checks<'_, '_, '_>,
    route: &[Motion],
    at: Point3,
    pass: u32,
) -> Result<(), PlanError> {
    if checks.exterior_transfer(route)? {
        return Ok(());
    }
    Err(checks
        .avoid_error(pass)
        .unwrap_or_else(|| route_error(checks, route, at)))
}

fn append_route(spans: &mut Vec<Span>, axis: Unit3, route: Vec<Motion>) {
    if !route.is_empty() {
        spans.push(Span::ConstantAxis {
            axis,
            moves: route
                .into_iter()
                .map(|motion| Move {
                    curve: motion.curve,
                    kind: motion.kind,
                    feed: Feed::Rapid,
                    tag: Default::default(),
                })
                .collect(),
        });
    }
}

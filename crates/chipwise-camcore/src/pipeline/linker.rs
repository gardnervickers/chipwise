//! Linker boundary and the direct retract placeholder.

use chipwise_contact::{PoseCurve, SweepOptions, ToolPose, swept_clearance, swept_gouge};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_toolpath::{
    Clearance, InterpRule, Move, MoveKind, MoveTag, Pose, PoseSample, RepositionReason, Span,
    Toolpath, ValidationCode,
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, ResolvedPass, Stage,
    resolve::{bad_parameter, linear_move, pose, sweep_options},
    validation_options,
};

/// Convert ordered checked pass pieces to canonical motion. A linker owns
/// entry, exit, order and clearance of every connector it supplies.
pub trait Linker: Send + Sync {
    /// Link passes in the operation's scene and stock state.
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError>;
}

/// Toy-strategy and test linker. Withdraws along the tool axis, checks a
/// direct traverse at clearance, then feeds in axially. WP-15 supplies
/// general linking, ordering, lead styles and entry fallbacks.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirectRetractLinker;

const AXIS_ROUNDOFF: f64 = 1.0e-12;

impl Linker for DirectRetractLinker {
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        let mut linker = Direct {
            job,
            stock_bounds: env.stock_bounds(&job.op, Stage::Linking)?,
            env,
            spans: Vec::new(),
        };
        let mut previous = None;
        for pass in passes {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let Some((first, last)) = pass
                .samples
                .first()
                .zip(pass.samples.last())
                .filter(|_| pass.samples.len() >= 2)
            else {
                return Err(linker.error(
                    None,
                    PlanErrorKind::InvalidInput,
                    "A resolved pass needs two or more poses.",
                ));
            };
            let fixed = pass
                .samples
                .iter()
                .all(|sample| first.axis.angle_to(&sample.axis) <= AXIS_ROUNDOFF);
            let start = pose(first);
            let end = ToolPose {
                tip: last.tip,
                axis: if fixed { first.axis } else { last.axis },
            };
            let top = linker.retract(start)?;
            let tag = MoveTag {
                pass: Some(pass.info.id),
                ..MoveTag::default()
            };
            if let Some(from) = previous {
                linker.traverse(from, top, &tag)?;
            }
            linker.axial(top, start, MoveKind::Plunge, &tag)?;
            if fixed {
                let mut moves = Vec::new();
                for pair in pass.samples.windows(2) {
                    env.cancellation.check(&job.op, Stage::Linking)?;
                    let [from, to] = [pair[0].tip, pair[1].tip];
                    if pair.iter().any(|sample| sample.axis != first.axis) {
                        linker.checked(
                            ToolPose {
                                tip: from,
                                axis: first.axis,
                            },
                            ToolPose {
                                tip: to,
                                axis: first.axis,
                            },
                        )?;
                    }
                    moves.push(Move {
                        curve: Curve3::Line { from, to },
                        kind: pair[1].kind,
                        feed: pair[1].feed,
                        tag: pair[1].tag.clone(),
                    });
                }
                linker.spans.push(Span::ConstantAxis {
                    axis: first.axis,
                    moves,
                });
            } else {
                linker.simultaneous(&pass.samples);
            }
            let raised = linker.retract(end)?;
            linker.axial(end, raised, MoveKind::Retract, &tag)?;
            previous = Some(raised);
        }
        Ok(linker.spans)
    }
}

struct Direct<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    stock_bounds: Option<Aabb3>,
    spans: Vec<Span>,
}

impl Direct<'_, '_, '_> {
    fn error(&self, location: Option<Point3>, kind: PlanErrorKind, message: &str) -> PlanError {
        PlanError::new(&self.job.op, Stage::Linking, location, kind, message)
    }

    fn retract(&self, pose: ToolPose) -> Result<ToolPose, PlanError> {
        let axis = pose.axis.get();
        let top = self.support(pose.tip, pose.axis);
        let lift = top.max(0.0) + self.job.clearance_margin + self.job.allowance;
        let tip = pose.tip + axis * lift;
        if !tip.is_finite() || tip == pose.tip {
            return Err(self.error(
                Some(pose.tip),
                PlanErrorKind::ToleranceNotAchievable,
                "The retract distance cannot be represented at this location.",
            ));
        }
        Ok(ToolPose {
            tip,
            axis: pose.axis,
        })
    }

    fn checked(&self, from: ToolPose, to: ToolPose) -> Result<(), PlanError> {
        let motion = linear_move(self.job, self.env, Stage::Linking, from, to)?;
        let options = sweep_options(self.env);
        let map = |error| PlanError::contact(&self.job.op, Stage::Linking, Some(from.tip), error);
        let report =
            swept_clearance(self.env.scene, self.env.assembly, &motion, options).map_err(map)?;
        if let Some(s) = bad_parameter(report.status) {
            return Err(self.error(
                Some(motion.pose(s).tip),
                PlanErrorKind::CollisionUnresolved,
                "The direct link cannot clear the tool assembly.",
            ));
        }
        let report = swept_gouge(
            self.env.scene,
            self.env.assembly,
            &motion,
            SweepOptions {
                tolerance: self.env.tolerance.total(),
                ..options
            },
        )
        .map_err(map)?;
        if let Some(s) = bad_parameter(report.status) {
            return Err(self.error(
                Some(motion.pose(s).tip),
                PlanErrorKind::CollisionUnresolved,
                "The direct link cannot clear the part and its machining allowance.",
            ));
        }
        Ok(())
    }

    fn axial(
        &mut self,
        from: ToolPose,
        to: ToolPose,
        kind: MoveKind,
        tag: &MoveTag,
    ) -> Result<(), PlanError> {
        self.checked(from, to)?;
        self.line(from, to, kind, tag);
        Ok(())
    }

    fn line(&mut self, from: ToolPose, to: ToolPose, kind: MoveKind, tag: &MoveTag) {
        self.spans.push(Span::ConstantAxis {
            axis: from.axis,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: from.tip,
                    to: to.tip,
                },
                kind,
                feed: self.job.feeds.for_kind(kind),
                tag: tag.clone(),
            }],
        });
    }

    fn traverse(&mut self, from: ToolPose, to: ToolPose, tag: &MoveTag) -> Result<(), PlanError> {
        let angle = from.axis.angle_to(&to.axis);
        if angle <= AXIS_ROUNDOFF
            && from.tip.distance(to.tip) <= validation_options(self.env).continuity
        {
            return Ok(());
        }
        let via = self.clearance_plane(from, to).ok_or_else(|| {
            self.error(
                Some(from.tip),
                PlanErrorKind::CollisionUnresolved,
                "The direct traverse has no common clearance plane above the part and stock.",
            )
        })?;
        self.checked(from, to)?;
        if angle <= AXIS_ROUNDOFF {
            if from.axis != to.axis {
                self.checked(
                    from,
                    ToolPose {
                        axis: from.axis,
                        ..to
                    },
                )?;
            }
            self.line(from, to, MoveKind::Rapid, tag);
        } else {
            self.spans.push(Span::Reposition {
                from: Pose {
                    tip: from.tip,
                    axis: from.axis,
                },
                to: Pose {
                    tip: to.tip,
                    axis: to.axis,
                },
                via,
                reason: RepositionReason::OrientationChange,
            });
        }
        Ok(())
    }

    fn support(&self, origin: Point3, axis: Unit3) -> f64 {
        self.env
            .bound_vertices(self.stock_bounds)
            .map(|p| (p - origin).dot(axis.get()))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    fn clearance_plane(&self, from: ToolPose, to: ToolPose) -> Option<Clearance> {
        let arc = from.axis.angle_to(&to.axis);
        let middle = Unit3::new(from.axis.get() + to.axis.get());
        let bands = self.env.assembly.bounding_cylinders();
        [Some(from.axis), Some(to.axis), middle]
            .into_iter()
            .flatten()
            .find_map(|normal| {
                // Triangle inequality bounds all intervening axes by the closer
                // endpoint. Use a stock support half-space and the
                // worst assembly projection permitted by that angular bound.
                let tilt = (from.axis.angle_to(&normal).max(to.axis.angle_to(&normal)) + arc / 2.0)
                    .min(std::f64::consts::PI);
                let cos = tilt.cos();
                let radial = tilt.min(std::f64::consts::FRAC_PI_2).sin();
                let forward = bands
                    .iter()
                    .map(|b| {
                        let axial = if cos < 0.0 {
                            (b.z_high * cos).min(b.z_low)
                        } else {
                            (b.z_low * cos).min(b.z_low)
                        };
                        axial - b.r_max * radial
                    })
                    .fold(0.0, f64::min);
                let level = self.support(from.tip, normal) + self.job.allowance;
                let tip_support = (to.tip - from.tip).dot(normal.get()).min(0.0);
                (tip_support + forward > level).then_some(Clearance::Plane {
                    point: from.tip + normal.get() * level,
                    normal,
                })
            })
    }

    fn simultaneous(&mut self, samples: &[PoseSample]) {
        // Adaptive contact uses certificates per interval. Its samples may
        // have very unequal spacing at the boundary between intervals.
        // Start a new span at corners the canonical three-sample heuristic
        // cannot interpret. No chord or sample is removed.
        let rule = InterpRule::TipLinearAxisSlerp;
        let candidate = Toolpath {
            op: self.job.op.clone(),
            tool: self.job.tool.clone(),
            spans: vec![Span::Simultaneous {
                samples: samples.to_vec(),
                rule,
            }],
            tolerance: Default::default(),
        };
        let mut start = 0;
        if let Err(errors) = candidate.validate(&validation_options(self.env)) {
            for error in errors {
                if matches!(
                    error.code,
                    ValidationCode::TipSpacing | ValidationCode::AxisSpacing
                ) && let Some(end) = error.item
                    && end > start
                {
                    self.spans.push(Span::Simultaneous {
                        samples: simultaneous_samples(&samples[start..=end]),
                        rule,
                    });
                    start = end;
                }
            }
        }
        self.spans.push(Span::Simultaneous {
            samples: simultaneous_samples(&samples[start..]),
            rule,
        });
    }
}

fn simultaneous_samples(samples: &[PoseSample]) -> Vec<PoseSample> {
    let mut result = samples.to_vec();
    if let [first, second, ..] = result.as_mut_slice() {
        first.kind = second.kind;
        first.feed = second.feed;
        first.tag = second.tag.clone();
    }
    result
}

use chipwise_contact::{
    ClearanceScene, LinearMove, PoseCurve, SweepOptions, SweepStatus, ToolPose, clearance, gouge,
    swept_clearance,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Curve3, Point3, Unit3, tolerance::ToleranceBudget};
use chipwise_toolpath::{MoveKind, Span, Toolpath, ValidateOptions};

#[derive(Debug, Clone, Copy)]
pub(super) struct Segment {
    pub from: ToolPose,
    pub to: ToolPose,
    pub kind: MoveKind,
    pub span: usize,
    pub item: usize,
    pub reposition: bool,
    curve: Option<Curve3>,
}

impl Segment {
    fn motion(self, assembly: &Assembly) -> Motion {
        match self.curve {
            Some(curve) => Motion::Circular {
                curve,
                axis: self.from.axis,
            },
            None => Motion::Linear(LinearMove::new(self.from, self.to, assembly).unwrap()),
        }
    }

    fn failure(self, tip: Point3) -> Witness {
        Witness {
            span: self.span,
            item: self.item,
            tip,
        }
    }
}

enum Motion {
    Linear(LinearMove),
    Circular { curve: Curve3, axis: Unit3 },
}

impl PoseCurve for Motion {
    fn pose(&self, s: f64) -> ToolPose {
        match self {
            Self::Linear(motion) => motion.pose(s),
            Self::Circular { curve, axis } => ToolPose {
                tip: curve.point_at(s * curve.length()),
                axis: *axis,
            },
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        match self {
            Self::Linear(motion) => motion.displacement_bound(s0, s1),
            Self::Circular { curve, .. } => {
                let (center, normal, helical) = match curve {
                    Curve3::Arc { center, normal, .. } => (*center, *normal, false),
                    Curve3::Helix { center, normal, .. } => (*center, *normal, true),
                    Curve3::Line { .. } => unreachable!(),
                };
                let normal = normal.get().normalize();
                let radial = |p: Point3| {
                    let offset = p - center;
                    (offset - normal * offset.dot(normal)).length()
                };
                let axial = (curve.end() - curve.start()).dot(normal).abs();
                // Curve3 applies an endpoint correction linearly over the move.
                let correction = (radial(curve.start()) - radial(curve.end())).abs()
                    + if helical { 0.0 } else { axial };
                let scale = curve.start().abs().max(curve.end().abs()).max_element();
                let roundoff = 32.0 * f64::EPSILON * (scale + curve.length());
                (s1 - s0).abs() * (curve.length() + correction + roundoff)
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Witness {
    pub span: usize,
    pub item: usize,
    pub tip: Point3,
}

pub(super) fn segments(path: &Toolpath) -> Vec<Segment> {
    let mut segments = Vec::new();
    for (span, entry) in path.spans.iter().enumerate() {
        match entry {
            Span::ConstantAxis { axis, moves } => {
                for (item, movement) in moves.iter().enumerate() {
                    segments.push(Segment {
                        from: ToolPose {
                            tip: movement.curve.start(),
                            axis: *axis,
                        },
                        to: ToolPose {
                            tip: movement.curve.end(),
                            axis: *axis,
                        },
                        kind: movement.kind,
                        span,
                        item,
                        reposition: false,
                        curve: (!matches!(movement.curve, Curve3::Line { .. }))
                            .then_some(movement.curve),
                    });
                }
            }
            Span::Simultaneous { samples, .. } => {
                for (item, pair) in samples.windows(2).enumerate() {
                    let [from, to] = [&pair[0], &pair[1]];
                    segments.push(Segment {
                        from: ToolPose {
                            tip: from.tip,
                            axis: from.axis,
                        },
                        to: ToolPose {
                            tip: to.tip,
                            axis: to.axis,
                        },
                        kind: to.kind,
                        span,
                        item: item + 1,
                        reposition: false,
                        curve: None,
                    });
                }
            }
            Span::Reposition { from, to, .. } => segments.push(Segment {
                from: ToolPose {
                    tip: from.tip,
                    axis: from.axis,
                },
                to: ToolPose {
                    tip: to.tip,
                    axis: to.axis,
                },
                kind: MoveKind::Rapid,
                span,
                item: 0,
                reposition: true,
                curve: None,
            }),
            _ => panic!("Unexpected span in the direct-retract toy strategy"),
        }
    }
    segments
}

pub(super) fn validate_options(assembly: &Assembly, budget: ToleranceBudget) -> ValidateOptions {
    ValidateOptions {
        budget,
        axis_lever: assembly.reach(),
        ..ValidateOptions::default()
    }
}

pub(super) fn gouge_limit(
    path: &Toolpath,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    budget: ToleranceBudget,
) -> Result<f64, Witness> {
    let mut max_depth: f64 = 0.0;
    for segment in segments(path)
        .into_iter()
        .filter(|segment| segment.kind.is_cutting())
    {
        let motion = segment.motion(assembly);
        let length = segment.curve.map_or_else(
            || segment.from.tip.distance(segment.to.tip),
            |curve| curve.length(),
        );
        let count = (length / 0.05).ceil().max(1.0) as usize;
        for i in 0..=count {
            let pose = motion.pose(i as f64 / count as f64);
            let report = gouge(scene, assembly, pose, budget.total()).unwrap();
            max_depth = max_depth.max(report.depth);
            if report.depth > budget.total() {
                return Err(segment.failure(pose.tip));
            }
        }
    }
    Ok(max_depth)
}

pub(super) fn collision_clear(
    path: &Toolpath,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    budget: ToleranceBudget,
) -> Result<(), Witness> {
    for segment in segments(path) {
        for pose in [segment.from, segment.to] {
            if !clearance(scene, assembly, pose, sweep_options(budget).tolerance)
                .unwrap()
                .ok
            {
                return Err(segment.failure(pose.tip));
            }
        }
        sweep(segment, scene, assembly, budget)?;
    }
    Ok(())
}

pub(super) fn rapid_clear(
    path: &Toolpath,
    stock: &ClearanceScene<'_>,
    assembly: &Assembly,
    budget: ToleranceBudget,
) -> Result<(), Witness> {
    for segment in segments(path)
        .into_iter()
        .filter(|s| s.kind == MoveKind::Rapid || s.reposition)
    {
        sweep(segment, stock, assembly, budget)?;
    }
    Ok(())
}

fn sweep(
    segment: Segment,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    budget: ToleranceBudget,
) -> Result<(), Witness> {
    let motion = segment.motion(assembly);
    let bad = match swept_clearance(scene, assembly, &motion, sweep_options(budget))
        .unwrap()
        .status
    {
        SweepStatus::Clear => return Ok(()),
        SweepStatus::Violation { s, .. } => s,
        SweepStatus::Unknown { s_range: [lo, hi] } => lo.midpoint(hi),
    };
    Err(segment.failure(motion.pose(bad).tip))
}

fn sweep_options(budget: ToleranceBudget) -> SweepOptions {
    SweepOptions {
        tolerance: budget.share(chipwise_geom::tolerance::ToleranceStage::Contact),
        ..SweepOptions::default()
    }
}

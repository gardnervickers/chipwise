use chipwise_contact::{
    ClearanceScene, LinearMove, PoseCurve, SweepOptions, SweepStatus, ToolPose, clearance, gouge,
    swept_clearance,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Curve3, Point3, tolerance::ToleranceBudget};
use chipwise_toolpath::{MoveKind, Span, Toolpath, ValidateOptions};

#[derive(Debug, Clone, Copy)]
pub(super) struct Segment {
    pub from: ToolPose,
    pub to: ToolPose,
    pub kind: MoveKind,
    pub span: usize,
    pub item: usize,
    pub reposition: bool,
}

impl Segment {
    fn motion(self, assembly: &Assembly) -> LinearMove {
        LinearMove::new(self.from, self.to, assembly).unwrap()
    }

    fn failure(self, tip: Point3) -> Witness {
        Witness {
            span: self.span,
            item: self.item,
            tip,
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
                    let Curve3::Line { from, to } = movement.curve else {
                        panic!("The direct-retract toy strategy only emits linear tip motions");
                    };
                    segments.push(Segment {
                        from: ToolPose {
                            tip: from,
                            axis: *axis,
                        },
                        to: ToolPose {
                            tip: to,
                            axis: *axis,
                        },
                        kind: movement.kind,
                        span,
                        item,
                        reposition: false,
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
        let count = (segment.from.tip.distance(segment.to.tip) / 0.05)
            .ceil()
            .max(1.0) as usize;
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

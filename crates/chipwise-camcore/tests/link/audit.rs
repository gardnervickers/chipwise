use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, PoseCurve, SweepOptions, SweepStatus, ToolPose,
    swept_clearance, swept_gouge,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{
    Curve3, Point3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_stockview::{CommitOptions, DexelStock, StockView, ToolTable};
use chipwise_toolpath::{MoveKind, Span, Toolpath, ValidateOptions};

pub(super) const BUDGET: ToleranceBudget = ToleranceBudget::roughing();

/// Match independent audit evidence by what was observed. Diagnostic
/// wording and which replay detects contact first can both vary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Violation {
    Scene,
    StockMargin,
    StockContact(MoveKind),
}

#[derive(Debug)]
pub(super) struct Failure {
    pub violation: Option<Violation>,
    pub span: usize,
    pub item: usize,
    pub reason: String,
}

struct FixedCurve {
    axis: Unit3,
    curve: Curve3,
    length: f64,
    travel: f64,
}

impl FixedCurve {
    fn new(axis: Unit3, curve: Curve3) -> Self {
        let length = curve.length();
        // The nominal circle/helix has constant speed. Curve3 applies a linear
        // correction, whose size is bounded by its validated endpoint tolerance.
        let travel = if curve.radius().is_some() {
            length + 2.0 * BUDGET.total()
        } else {
            length
        };
        Self {
            axis,
            curve,
            length,
            travel,
        }
    }
}

impl PoseCurve for FixedCurve {
    fn pose(&self, s: f64) -> ToolPose {
        ToolPose {
            tip: self.curve.point_at(self.length * s),
            axis: self.axis,
        }
    }

    fn displacement_bound(&self, a: f64, b: f64) -> f64 {
        (b - a).abs() * self.travel
    }
}

struct Motion {
    span: Span,
    kind: MoveKind,
}

impl Motion {
    fn curve(&self, assembly: &Assembly) -> Box<dyn PoseCurve> {
        let pose = |tip: Point3, axis: Unit3| ToolPose { tip, axis };
        match &self.span {
            Span::ConstantAxis { axis, moves } => Box::new(FixedCurve::new(*axis, moves[0].curve)),
            Span::Simultaneous { samples, .. } => Box::new(
                LinearMove::new(
                    pose(samples[0].tip, samples[0].axis),
                    pose(samples[1].tip, samples[1].axis),
                    assembly,
                )
                .unwrap(),
            ),
            Span::Reposition { from, to, .. } => Box::new(
                LinearMove::new(pose(from.tip, from.axis), pose(to.tip, to.axis), assembly)
                    .unwrap(),
            ),
            _ => unreachable!("the audit only handles linker motion"),
        }
    }

    fn lateral_link(&self) -> bool {
        if self.kind != MoveKind::Link {
            return false;
        }
        match &self.span {
            Span::ConstantAxis { axis, moves } => match moves[0].curve {
                Curve3::Line { from, to } => {
                    let travel = to - from;
                    travel.cross(axis.get()).length() > 1e-10 * travel.length()
                }
                _ => true,
            },
            Span::Simultaneous { .. } => true,
            _ => false,
        }
    }
}

fn motion(span: &Span) -> Vec<Motion> {
    match span {
        Span::ConstantAxis { axis, moves } => moves
            .iter()
            .map(|m| Motion {
                span: Span::ConstantAxis {
                    axis: *axis,
                    moves: vec![m.clone()],
                },
                kind: m.kind,
            })
            .collect(),
        Span::Simultaneous { samples, rule } => samples
            .windows(2)
            .map(|pair| {
                let mut samples = pair.to_vec();
                samples[0].kind = samples[1].kind;
                samples[0].feed = samples[1].feed;
                samples[0].tag = samples[1].tag.clone();
                Motion {
                    kind: samples[1].kind,
                    span: Span::Simultaneous {
                        samples,
                        rule: *rule,
                    },
                }
            })
            .collect(),
        Span::Reposition { .. } => vec![Motion {
            span: span.clone(),
            kind: MoveKind::Rapid,
        }],
        _ => panic!("this coupon uses cutting and linker motion only"),
    }
}

pub(super) fn audit(
    path: &Toolpath,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    incoming: &DexelStock,
) -> Result<f64, Failure> {
    audit_with_margin(path, scene, assembly, incoming, 0.0)
}

/// Audit the full assembly against a positive stock margin on lateral fed
/// links. A purely axial lift can start tangent to its just-cut surface.
pub(super) fn audit_with_margin(
    path: &Toolpath,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    incoming: &DexelStock,
    link_margin: f64,
) -> Result<f64, Failure> {
    let validation = ValidateOptions {
        budget: BUDGET,
        axis_lever: assembly.reach(),
        ..ValidateOptions::default()
    };
    path.validate(&validation).map_err(|errors| Failure {
        violation: None,
        span: 0,
        item: 0,
        reason: format!("canonical validation: {errors:?}"),
    })?;
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), assembly.clone());
    let commit = CommitOptions {
        budget: BUDGET,
        ..CommitOptions::default()
    };
    let mut stock = incoming.clone();
    let collision = SweepOptions {
        tolerance: BUDGET.share(ToleranceStage::Contact),
        ..SweepOptions::default()
    };
    for (span, span_data) in path.spans.iter().enumerate() {
        for (item, m) in motion(span_data).into_iter().enumerate() {
            let fail = |reason| Failure {
                span,
                item,
                reason,
                violation: None,
            };
            let violation = |kind, reason| Failure {
                violation: Some(kind),
                ..fail(reason)
            };
            let contact = |reason| violation(Violation::StockContact(m.kind), reason);
            if m.kind != MoveKind::Cut {
                let curve = m.curve(assembly);
                let prove = |kind, name: &str, status: SweepStatus<_>| match status {
                    SweepStatus::Clear => Ok(()),
                    SweepStatus::Violation { s, .. } => Err(violation(
                        kind,
                        format!("{name} violation at {}", curve.pose(s).tip),
                    )),
                    SweepStatus::Unknown { s_range } => {
                        Err(fail(format!("{name} unresolved at {s_range:?}")))
                    }
                };
                prove(
                    Violation::Scene,
                    "scene collision",
                    swept_clearance(scene, assembly, curve.as_ref(), collision)
                        .map_err(|e| fail(e.to_string()))?
                        .status,
                )?;
                let gouge = swept_gouge(
                    scene,
                    assembly,
                    curve.as_ref(),
                    SweepOptions {
                        tolerance: BUDGET.total(),
                        ..collision
                    },
                )
                .map_err(|e| fail(e.to_string()))?;
                match gouge.status {
                    SweepStatus::Clear => {}
                    SweepStatus::Violation { s, .. } => {
                        return Err(fail(format!("part gouge at {}", curve.pose(s).tip)));
                    }
                    SweepStatus::Unknown { s_range } => {
                        return Err(fail(format!("part gouge unresolved at {s_range:?}")));
                    }
                }
                let strict_link = link_margin > 0.0 && m.lateral_link();
                let mut stock_scene = ClearanceScene::new();
                stock_scene
                    .add_source(
                        "replayed stock",
                        if m.kind == MoveKind::Rapid || strict_link {
                            ObstacleKind::Fixture
                        } else {
                            ObstacleKind::Stock
                        },
                        stock.distance_source().map_err(|e| fail(e.to_string()))?,
                        0.0,
                        0.0,
                    )
                    .map_err(|e| fail(e.to_string()))?;
                // A lateral link with a prescribed margin must clear with the
                // cutting body as well as its shaft. Replay below independently
                // checks immediate stock contact and shadow removal.
                prove(
                    if strict_link {
                        Violation::StockMargin
                    } else {
                        Violation::StockContact(m.kind)
                    },
                    if strict_link {
                        "required whole-tool stock margin"
                    } else {
                        "stock assembly collision"
                    },
                    swept_clearance(
                        &stock_scene,
                        assembly,
                        curve.as_ref(),
                        SweepOptions {
                            required_margin: if strict_link { link_margin } else { 0.0 },
                            ..collision
                        },
                    )
                    .map_err(|e| fail(e.to_string()))?
                    .status,
                )?;
            }

            let mut small = Toolpath {
                spans: vec![m.span],
                op: path.op.clone(),
                tool: path.tool.clone(),
                tolerance: path.tolerance,
            };
            let next = stock
                .commit(&small, &tools, commit)
                .map_err(|e| fail(e.to_string()))?;
            let actual = next.last_commit().unwrap();
            if !actual.collisions.is_empty() {
                return Err(contact(format!(
                    "{:?} simulator collisions: {:?}",
                    m.kind, actual.collisions
                )));
            }
            if !m.kind.is_cutting() && actual.removed_mm3 != 0.0 {
                return Err(contact(format!(
                    "{:?} removed {} mm³",
                    m.kind, actual.removed_mm3
                )));
            }
            if m.kind == MoveKind::Link {
                // When the simulator reports no removal on a link, also
                // replay the same curve as a cut on a private snapshot.
                match &mut small.spans[0] {
                    Span::ConstantAxis { moves, .. } => moves[0].kind = MoveKind::Cut,
                    Span::Simultaneous { samples, .. } => {
                        for s in samples {
                            s.kind = MoveKind::Cut;
                        }
                    }
                    _ => unreachable!(),
                }
                let shadow = stock
                    .commit(&small, &tools, commit)
                    .map_err(|e| fail(e.to_string()))?;
                let removed = shadow.last_commit().unwrap().removed_mm3;
                if removed > 1.0e-9 {
                    return Err(contact(format!("link would remove {removed} mm³")));
                }
            }
            if actual.removed_mm3 > 0.0 {
                // The audit only consumes occupancy and collision geometry.
                // Reuse the existing boundary cache when geometry is unchanged.
                stock = next;
            }
        }
    }
    let whole = incoming.commit(path, &tools, commit).map_err(|e| Failure {
        violation: None,
        span: 0,
        item: 0,
        reason: e.to_string(),
    })?;
    if !whole.last_commit().unwrap().collisions.is_empty()
        || (whole.remaining_mm3() - stock.remaining_mm3()).abs() > 1e-8
    {
        return Err(Failure {
            violation: None,
            span: 0,
            item: 0,
            reason: "whole-path replay disagrees with segmented replay".into(),
        });
    }
    Ok(whole.last_commit().unwrap().removed_mm3)
}

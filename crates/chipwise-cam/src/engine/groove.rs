//! A prepared pass begins and ends at the opening. The linker owns every air
//! move (including the bore descent) and may not omit a blocked pass.
use super::{
    NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlanOperation, PlannedOperation,
    input_error,
    spec::params::{self, Param},
};
use crate::intent::{GrooveAccess, GrooveIntent};
use chipwise_camcore::{
    link::{LinkOptions, OrderingMode, StockLinking},
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_geom::{Point2, plane2d::Seg2};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::Value;

pub(super) struct Planner;

fn parameter<'a>(op: PlanOperation<'a>, p: &Param<f64>) -> Option<&'a Value> {
    p.get(op.overrides())
        .or_else(|| p.get_resolved(op.params()))
        .or_else(|| p.get(op.calculated()))
        .filter(|v| !v.is_null())
}

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let invalid = |s: String| input_error(op, s);
        let id = input
            .require_tool_id("Select a square slot mill with a measured head and reduced neck.")?;
        let number = |p: &Param<f64>, default: Option<f64>| {
            match parameter(op, p) {
                Some(value) => p.decode(Some(value)),
                None => default,
            }
            .ok_or_else(|| invalid(format!("Enter a finite {}.", p.label())))
        };
        let positive = |p: &Param<f64>| {
            number(p, None).and_then(|n| {
                if n > 0. {
                    Ok(n)
                } else {
                    Err(invalid(format!("{} must be positive.", p.label())))
                }
            })
        };
        let leave = |p: &Param<f64>| {
            number(p, Some(0.)).and_then(|n| {
                if n >= 0. {
                    Ok(n)
                } else {
                    Err(invalid(format!("{} cannot be negative.", p.label())))
                }
            })
        };
        let geo = input.geometry;
        let missing =
            || invalid("Pick a prismatic groove floor or the underside of its lip.".into());
        if op.targets().is_none() {
            return Err(missing());
        }
        let goal = GrooveIntent {
            frame: input.frame.clone().map_err(invalid)?,
            faces: serde_json::from_value(geo["faces"].clone()).map_err(|_| missing())?,
            access: serde_json::from_value(geo["access"].clone()).map_err(|_| missing())?,
            floor_z: geo["floor_z"].as_f64().ok_or_else(missing)?,
            roof_z: geo["roof_z"].as_f64().ok_or_else(missing)?,
            wall_allowance_mm: leave(&params::LEAVE_WALLS)?,
            floor_allowance_mm: leave(&params::LEAVE_FLOORS)?,
            roof_allowance_mm: leave(&params::LEAVE_ROOF)?,
        };
        let feed = positive(&params::FEED)?;
        let plunge = positive(&params::PLUNGE)?;
        let rpm = op
            .stamp_spindle_speed(std::sync::Arc::new(|op| {
                params::SPINDLE_RPM
                    .decode(parameter(op, &params::SPINDLE_RPM))
                    .filter(|r| *r > 0.)
            }))
            .ok_or_else(|| invalid("Set the slot mill spindle speed.".into()))?;
        let stepdown = positive(&params::STEPDOWN)?;
        let stepover = positive(&params::STEPOVER)?;
        let bound = |key: &str| -> Result<Point2, NextPlanError> {
            let b = &input.operation_setup["stock"][key];
            Ok(Point2::new(
                b[0].as_f64().ok_or_else(missing)?,
                b[1].as_f64().ok_or_else(missing)?,
            ))
        };
        let stock = [bound("min")?, bound("max")?];
        let top = input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(missing)?;
        let assembly = input.assembly(id).map_err(invalid)?;
        input.plan_intent(id, goal, chain, |goal| {
            let pattern = Groove {
                goal,
                assembly: &assembly,
                top,
                stepover,
                stepdown,
                stock,
            };
            let mut links = LinkOptions::default();
            links.schedule.ordering = OrderingMode::AsPrepared;
            // Every non-cutting motion must fit the pre-existing access,
            // even before the first head band has been removed.
            links.stock.linking = StockLinking::Incoming;
            if let Some(z) = params::CLEARANCE.decode(parameter(op, &params::CLEARANCE)) {
                goal.frame.raise_clearance(&mut links, z);
            }
            let chart = goal.frame.chart();
            let mut planned = chain(
                &OpInput {
                    op: OpId(op.id().into()),
                    tool: ToolId(id.into()),
                    chart: &chart,
                    region: None,
                    policy: &goal.frame.policy(),
                    pattern: &pattern,
                    projection: Projection::CheckOnlyAnalytic,
                    fit_located_arcs: false,
                    collision_response: CollisionResponse::Fail,
                    allowance: 0.,
                    depth: goal.floor_z + goal.floor_allowance_mm,
                    feeds: MoveFeeds {
                        cut: feed,
                        lead: plunge,
                        plunge,
                        ramp: plunge,
                        link: plunge,
                        retract: plunge,
                        rapid: None,
                    },
                    clearance_margin: links.clearance.safe_distance,
                    parameters: Default::default(),
                },
                links,
            )
            .map_err(|e| super::contour::bands::link_error(e, input.resolved_setup))?;
            // A collision preview can retain part of a failed chain for
            // inspection. A partial groove is never a valid insertion cycle.
            if let Some(refusal) = planned.collision_refusal.take() {
                return Err((*refusal).into());
            }
            if !planned.omitted.is_empty()
                || !planned.collisions.is_empty()
                || planned.collisions_kept
            {
                return Err(invalid(
                    "Groove requires a complete clear route through the opening.".into(),
                ));
            }
            planned.spindle_rpm = Some(rpm);
            Ok(planned)
        })
    }
}

struct Groove<'a> {
    goal: &'a GrooveIntent,
    assembly: &'a Assembly,
    top: f64,
    stepover: f64,
    stepdown: f64,
    stock: [Point2; 2],
}

impl Pattern for Groove<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |why: &str| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                why,
            )
        };
        let CutterShape::TSlot {
            diameter,
            width,
            neck_diameter,
        } = *ctx.cutter.shape()
        else {
            return Err(invalid(
                "Groove requires a square slot mill with a reduced neck.",
            ));
        };
        let radius = diameter * 0.5;
        let goal = self.goal;
        let bottom = goal.floor_z + goal.floor_allowance_mm;
        let high = goal.roof_z - goal.roof_allowance_mm - width;
        if high < bottom - 1e-8 {
            return Err(invalid(
                "The head is thicker than the space between the roof and floor allowances.",
            ));
        }
        let (mouth, wall) = match goal.access {
            GrooveAccess::Bore {
                aperture,
                radius: outer,
                ..
            } => {
                if aperture <= radius {
                    return Err(invalid(
                        "The slot mill head cannot enter or leave through the bore.",
                    ));
                }
                (aperture, outer)
            }
            GrooveAccess::Rail {
                throat, half_width, ..
            } => (throat, half_width),
        };
        let offset = wall - goal.wall_allowance_mm - radius;
        if offset < 0. || wall - goal.wall_allowance_mm <= mouth {
            return Err(invalid(
                "The slot mill or wall allowance does not fit this groove.",
            ));
        }
        if offset + neck_diameter * 0.5 >= mouth {
            return Err(invalid(
                "The slot mill neck would hit the lip before reaching the groove wall.",
            ));
        }
        // At maximum lateral displacement the neck has this much room
        // on its near side. Require the entire non-cutting assembly to fit
        // that opening right up to the top of the projected blank. This
        // also catches a wide shoulder above a short neck before linking.
        let opening_diameter = 2. * (mouth - offset);
        let reach = self
            .assembly
            .reach_for_opening(opening_diameter)
            .map_err(|_| invalid("The slot mill has no usable neck clearance."))?;
        if bottom + reach <= self.top {
            return Err(invalid(
                "The shoulder or holder reaches the lip. Use a longer reduced neck or more exposed length.",
            ));
        }
        // Adjacent head bands overlap even if the requested step exceeds
        // the head thickness. No axial cut under the roof is ever required.
        let levels = ((high - bottom).max(0.) / self.stepdown.min(width)).ceil() as usize;
        let first = (mouth - radius).max(0.);
        // A through rail narrower than the head has an unavoidable first
        // bite on both sides. Open it on centre before widening either side.
        let opening = radius > mouth;
        let tracks = ((offset - first) / self.stepover.min(radius)).ceil() as usize;
        if levels
            .saturating_add(1)
            .saturating_mul(tracks.saturating_add(usize::from(opening)))
            > 4096
        {
            return Err(invalid(
                "Too many groove passes. Increase the axial or radial increment.",
            ));
        }
        let mut passes = Vec::new();
        let mut pass = |z, segments| {
            let mut info = PassInfo::cut(passes.len() as u32, z);
            info.prepared_entry = true;
            passes.push(Pass::Chart {
                info,
                path: ChartPath {
                    segments,
                    depths: None,
                    intent: None,
                },
                projection: None,
            });
        };
        for i in 0..=levels {
            let z = if levels == 0 {
                bottom
            } else {
                high - (high - bottom) * i as f64 / levels as f64
            };
            for j in usize::from(!opening)..=tracks {
                let at = if j == 0 {
                    0.
                } else {
                    first + (offset - first) * j as f64 / tracks as f64
                };
                match goal.access {
                    GrooveAccess::Bore { center, .. } => {
                        let right = center + Point2::new(at, 0.);
                        let left = center - Point2::new(at, 0.);
                        pass(
                            z,
                            vec![
                                Seg2::Line {
                                    from: center,
                                    to: right,
                                },
                                Seg2::Arc {
                                    from: right,
                                    to: left,
                                    center,
                                    ccw: true,
                                },
                                Seg2::Arc {
                                    from: left,
                                    to: right,
                                    center,
                                    ccw: true,
                                },
                                Seg2::Line {
                                    from: right,
                                    to: center,
                                },
                            ],
                        );
                    }
                    GrooveAccess::Rail { start, end, .. } => {
                        let dir = (end - start) / start.distance(end);
                        let [lo, hi] = self.stock;
                        // Clear the whole projected blank even if the slot
                        // runs obliquely or stock extends past either end.
                        let center = (lo + hi) * 0.5;
                        let half =
                            ((hi.x - lo.x) * dir.x.abs() + (hi.y - lo.y) * dir.y.abs()) * 0.5;
                        let mid = start + dir * (center - start).dot(dir);
                        let run = dir * (half + radius + 2.);
                        let side = dir.perp() * at;
                        pass(
                            z,
                            vec![Seg2::Line {
                                from: mid - run - side,
                                to: mid + run - side,
                            }],
                        );
                        if at > 0. {
                            pass(
                                z,
                                vec![Seg2::Line {
                                    from: mid + run + side,
                                    to: mid - run + side,
                                }],
                            );
                        }
                    }
                }
            }
        }
        Ok(passes)
    }
}

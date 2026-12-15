//! Bridge the setup-local hole targets produced by STEP recognition into the
//! part-frame hole strategy. The operation uses the same incoming stock,
//! fixture assembly, clearance scene and linker as the other native strategies.
//!
//! Depth overrides are signed setup coordinates. The explicit tip override
//! takes precedence over a feature floor and drill-point, breakthrough or tap
//! lead compensation. A through bore also clears any remaining stock
//! backing its open exit before adding breakthrough. Flat CAD bottoms cap pointed drill
//! tips. A modeled drill-point cone supplies a separate tip limit when recognized.
//!
//! Boring uses the authored helix pitch or calculated axial stepdown. Thread
//! milling uses the recognized pitch. With a clockwise cutter, an internal
//! right-hand thread climbs bottom-up and cuts conventionally top-down.

use crate::spec::OpKind;
use std::collections::BTreeMap;

use chipwise_camcore::{
    chart::ChartGeometry,
    link::{ClearanceChoice, LinkOptions, OrderingMode},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, PlanErrorKind},
    select::{AvoidGeometry, Selection, Target, select_hole_mouths},
};
use chipwise_geom::{
    Aabb2, FaceId, Point2, Point3, RemovalCylinder, TriMesh, Unit3, UnitIn, Vec2, Vec3,
    removal::RemovalVolumes,
};
use chipwise_ops_prismatic::holes::{
    Hole, HoleKind, HoleNote, Holes, RPlane, Thread, ThreadMill, ThreadMillForm,
};
use chipwise_part_insight::ThreadHand;
use chipwise_stockview::{Grid2, PlaneFrame, StockView};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use super::PlanOperation;
use super::spec::heights::{self, HoleAnchor, Level, Resolved, Slot};
use super::spec::params::{self, Param};
use super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation, environment};
use crate::{Operation, cutting::BoreExit, fixtures::DrillBreakthrough, timing};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let prepare = timing::stage("hole target preparation");
        let invalid = |message| super::input_error(operation, message);
        let geometry = input.geometry;
        if regions(geometry).all(|group| group["centers"].as_array().is_none_or(Vec::is_empty)) {
            return Ok(PlannedOperation::default());
        }
        let resolved = input.frame.clone().map_err(invalid)?;
        let axis = resolved.axis;
        let chart = resolved.chart();
        let tool = input.require_tool("Select a tool compatible with the hole geometry.")?;
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| invalid("The hole tool needs a catalog ID.".into()))?;
        let tool_diameter = tool["diameter"]
            .as_f64()
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| invalid("The hole tool needs a positive diameter.".into()))?;
        let kind = kind(operation, tool).map_err(invalid)?;
        if kind == HoleKind::Bore
            && operation
                .overrides()
                .get(params::STEPOVER.key())
                .is_some_and(|v| !v.is_null())
        {
            return Err(invalid(
                "Bore stepover is unsupported. Remove the stepover override.".into(),
            ));
        }
        let threading = matches!(kind, HoleKind::Tapping | HoleKind::ThreadMill);
        let requested_hand = if threading {
            thread_choice(operation, &params::THREAD_HAND, "right", "left")
                .map_err(invalid)?
                .map(|left| {
                    if left {
                        ThreadHand::Left
                    } else {
                        ThreadHand::Right
                    }
                })
        } else {
            None
        };
        let tool_hand = if threading {
            match tool["thread_hand"].as_str() {
                Some("right") => Some(ThreadHand::Right),
                Some("left") => Some(ThreadHand::Left),
                None if tool["thread_hand"].is_null() => None,
                _ => return Err(invalid("The tool needs a valid thread hand.".into())),
            }
        } else {
            None
        };
        if kind == HoleKind::Tapping
            && (requested_hand == Some(ThreadHand::Left) || tool_hand == Some(ThreadHand::Left))
        {
            return Err(invalid(
                "This rigid tapping cycle requires a right-hand thread and tap.".into(),
            ));
        }
        let requested_top_down = if kind == HoleKind::ThreadMill {
            thread_choice(
                operation,
                &params::THREAD_DIRECTION,
                "bottom_up",
                "top_down",
            )
            .map_err(invalid)?
        } else {
            None
        };
        let mut thread_mill = if kind == HoleKind::ThreadMill {
            Some(thread_mill_parameters(operation, tool).map_err(invalid)?)
        } else {
            None
        };
        if matches!(kind, HoleKind::Tapping) && !input.job().rigid_tapping() {
            return Err(invalid("This machine doesn't tap rigidly.".into()));
        }
        let selection = selection(operation).map_err(invalid)?;
        let number = |param: &Param<f64>| optional_number(operation, param).map_err(invalid);
        let positive = |param: &Param<f64>| {
            number(param)?.filter(|value| *value > 0.0).ok_or_else(|| {
                invalid(format!(
                    "Supply a positive {} for hole making.",
                    param.key()
                ))
            })
        };
        let rpm = match operation.stamp_spindle_speed(std::sync::Arc::new(|op| {
            optional_number(op, &params::SPINDLE_RPM)
                .ok()
                .flatten()
                .map(f64::round)
                .filter(|rpm| *rpm > 0.0)
        })) {
            Some(rpm) => rpm,
            None => positive(&params::SPINDLE_RPM)?.round(),
        };
        if rpm <= 0.0 {
            return Err(invalid("Spindle speed rounds to zero RPM.".into()));
        }
        let feed = positive(&params::FEED)?;
        let plunge = number(&params::PLUNGE)?.unwrap_or(feed);
        let dwell = number(&params::DWELL)?
            .or(number(&params::LEGACY_DWELL)?)
            .filter(|seconds| *seconds != 0.0);
        let peck = number(&params::PECK)?.filter(|distance| *distance != 0.0);
        let chip_break = number(&params::CHIP_BREAK)?;
        let (peck, chip_break, dwell, bore_stop) =
            cycle_parameters(operation, kind, peck, chip_break, dwell).map_err(invalid)?;
        let helix_pitch = number(&params::HELIX_PITCH)?.or(number(&params::STEPDOWN)?);
        let clearance = number(&params::CLEARANCE)?;
        let point_angle = tool["point_angle"].as_f64().map(f64::to_radians);
        let stock_bottom = input.operation_setup["stock"]["min"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no bottom level.".into()))?;
        let part_bottom = input.operation_setup["part_bounds"]["min"][2].as_f64();
        let features = hole_features(input.part);
        let mut candidates = Vec::new();
        let mut incompatible = Vec::new();
        let mut tap_pilot = None;
        let breakthrough = number(&params::BREAKTHROUGH)?.unwrap_or(1.0);
        let heights = heights::resolve_for(
            operation.kind(),
            operation.overrides(),
            input.operation_setup,
        )
        .map_err(invalid)?;
        if heights
            .as_ref()
            .is_some_and(|h| h.drill_tip_through_bottom.is_some())
            && !(kind == HoleKind::Drilling
                || kind == HoleKind::Bore && operation.kind() != OpKind::Counterbore)
        {
            return Err(invalid(
                "Breakthrough applies only to drilling or helical boring.".into(),
            ));
        }
        let CycleLevels {
            initial: clearance,
            r_plane,
            transfer_floor,
        } = CycleLevels::read(heights.as_ref(), clearance);
        let axial_stock = axial_stock(operation).map_err(invalid)?;
        let radial_stock = number(&params::LEAVE_WALLS)?
            .or(number(&params::STOCK_TO_LEAVE)?)
            .unwrap_or(0.0);
        for group in regions(geometry) {
            let Some(centers) = group["centers"].as_array() else {
                continue;
            };
            let hand = if threading {
                crate::plan::thread_hand(group)
            } else {
                None
            };
            let dimensions = Dimensions::read(
                group,
                operation,
                kind,
                stock_bottom,
                part_bottom,
                tool_diameter,
                point_angle,
                breakthrough,
                heights.as_ref(),
            )
            .map_err(invalid)?;
            let tool_fits = if kind == HoleKind::Bore {
                dimensions.diameter - 2.0 * radial_stock - tool_diameter
                    > input.job().finish_tolerance_mm()
            } else {
                dimensions
                    .tool_fits(
                        operation,
                        kind,
                        tool_diameter,
                        input.job().finish_tolerance_mm(),
                    )
                    .map_err(invalid)?
            };
            if !tool_fits && !matches!(kind, HoleKind::Drilling | HoleKind::Bore) {
                continue;
            }
            // A picked spot drill that cannot cut a countersink seat whole
            // leaves it, as the cutting data refused it, whatever the feeds.
            if kind == HoleKind::SpotDrill && crate::job::seat_fit(tool, group).is_err() {
                continue;
            }
            if kind == HoleKind::Tapping && dimensions.thread.is_none() {
                let diameter = group["start_diameter"].as_f64();
                if group["finished_thread_diameter"] != true
                    && diameter.is_some_and(|d| {
                        (tool_diameter - d) / 2.0 > input.job().finish_tolerance_mm()
                    })
                {
                    return Err(invalid("The STEP hole shows the tap-drill diameter. Select finished thread geometry to clear the tap's major diameter.".into()));
                }
                if let Some(diameter) = diameter {
                    tap_pilot =
                        Some(tap_pilot.map_or(diameter, |current: f64| current.max(diameter)));
                }
            }
            let tool_gap = dimensions.diameter - tool_diameter;
            let cuts_modeled_wall = match kind {
                HoleKind::Bore | HoleKind::Counterbore => {
                    tool_gap - 2.0 * radial_stock > input.job().finish_tolerance_mm()
                }
                HoleKind::Drilling => tool_gap.abs() <= 1e-6,
                _ => false,
            };
            for (index, center) in centers.iter().enumerate() {
                let [x, y]: [f64; 2] = serde_json::from_value(center.clone())
                    .map_err(|error| invalid(format!("Invalid hole center: {error}")))?;
                let uv = Point2::new(x, y);
                let mouth = chart
                    .lift(uv, dimensions.top)
                    .map_err(|error| invalid(error.to_string()))?
                    .point;
                let feature_id = group["features"][index].as_str();
                let feature = feature_id.and_then(|id| features.get(id).copied());
                let hole_axis = feature_axis(feature, axis, mouth).map_err(invalid)?;
                if overlaps_avoid_faces(&selection, feature) {
                    continue;
                }
                let face_match = if let Target::Faces(faces) = &selection.target {
                    feature_id.is_some_and(|id| {
                        group["hole_faces"][id]
                            .as_array()
                            .is_some_and(|actual| matches_faces(faces, actual))
                            || operation.targets().is_some_and(|targets| {
                                targets.features.iter().any(|target| target == id)
                            })
                    })
                } else {
                    false
                };
                let bore_volume = (cuts_modeled_wall && operation.geometry().is_none())
                    .then(|| {
                        let bottom = group["bottom_z"]
                            .as_f64()
                            .or_else(|| group["floor_z"].as_f64())?;
                        let depth = (dimensions.top - bottom).min(dimensions.depth);
                        let feature = feature?;
                        let mesh = input.part_mesh().ok()?;
                        if matches!(kind, HoleKind::Bore | HoleKind::Counterbore)
                            && feature["record"]["interrupted"] != true
                        {
                            let requested = RemovalCylinder::new(
                                mouth,
                                hole_axis,
                                depth,
                                dimensions.diameter / 2.,
                            )?;
                            return Some(
                                milled_opening(input.part, mesh, feature, requested)
                                    .into_iter()
                                    .collect(),
                            );
                        }
                        Some(modeled_bore(
                            input.part,
                            mesh,
                            feature,
                            mouth,
                            hole_axis,
                            dimensions.diameter,
                            // A bore programmed short of the hole's floor,
                            // such as one cut halfway from each end, is
                            // authorized down to its own floor.
                            depth,
                        ))
                    })
                    .flatten()
                    .unwrap_or_default();
                if !tool_fits {
                    incompatible.push((candidates.len(), mouth));
                }
                candidates.push((
                    Hole {
                        mouth,
                        axis: hole_axis,
                        depth_mm: dimensions.depth,
                        diameter_mm: dimensions.diameter,
                        through: dimensions.through,
                        thread: dimensions.thread,
                        thread_pitch_mm: dimensions.thread_pitch,
                        tip_depth_mm: dimensions.tip_depth,
                    },
                    (
                        uv,
                        dimensions
                            .thread
                            .map_or(dimensions.diameter, |t| t.major_diameter_mm)
                            .max(tool_diameter)
                            / 2.0,
                        face_match,
                    ),
                    hand,
                    bore_volume,
                    dimensions.backing_allowance,
                ));
            }
        }
        // A tap has a full-diameter face at its tip. Leave room for the
        // stock clearance envelope over the tapered wall of the spot.
        let retract = if kind == HoleKind::Tapping
            && candidates.iter().any(|(hole, ..)| hole.thread.is_some())
        {
            1.0
        } else {
            0.5
        };
        let mut strategy = Holes {
            holes: Vec::new(),
            axis,
            kind,
            tool_diameter_mm: tool_diameter,
            point_angle_rad: point_angle,
            spot_diameter_mm: number(&params::SPOT_DIAMETER)?,
            peck_mm: peck,
            chip_break_mm: chip_break,
            dwell_s: dwell,
            bore_stop,
            tap_pitch_mm: if thread_mill
                .is_some_and(|mill| mill.form == ThreadMillForm::SinglePoint)
            {
                None
            } else {
                tool["pitch_mm"].as_f64()
            },
            tap_pilot_diameter_mm: tap_pilot,
            // A plug tap's longer lead comes from the tool library unless
            // the operation sets one.
            tap_lead_mm: match number(&params::TAP_LEAD)? {
                Some(lead) => Some(lead),
                None => tool_lead(tool).map_err(invalid)?,
            },
            thread_mill,
            helix_pitch_mm: helix_pitch,
            bore_finish_allowance_mm: number(&params::BORE_FINISH_ALLOWANCE)?,
            breakthrough_mm: breakthrough,
            axial_stock_mm: axial_stock,
            radial_stock_mm: radial_stock,
            retract_mm: number(&params::RETRACT_DISTANCE)?.unwrap_or(retract),
            initial_clearance_mm: clearance,
            r_plane,
        };
        let stock_top = input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(|| invalid("The setup stock has no top level.".into()))?;
        let clearance_choice = clearance
            .map(|level| {
                chart.lift(Point2::ZERO, level).map(|p| {
                    ClearanceChoice::Explicit(chipwise_toolpath::Clearance::Plane {
                        point: p.point,
                        normal: axis,
                    })
                })
            })
            .transpose()
            .map_err(|error| invalid(error.to_string()))?
            .unwrap_or_default();
        // The final strategy receives physical avoid zones for swept validation.
        // The mouth query also applies the chart containment and exclusions.
        let mouth_coordinates: Vec<_> = candidates
            .iter()
            .map(|(_, selection, ..)| *selection)
            .collect();
        let empty_pattern = strategy.clone();
        let op = OpInput {
            op: OpId(operation.id().to_owned()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &empty_pattern,
            policy: &resolved.policy(),
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: stock_top,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: 2.0,
            parameters: Default::default(),
        };
        let selected = op.with_selection(&selection);
        let op = selected.as_input();
        // A machine body or fixture witness stays with the error, so the
        // refusal names what was hit instead of guessing from the text.
        let to_next_error = |error: PlanError| {
            if error.pose_hit.is_some()
                || error.assembly_contact.is_some()
                || matches!(
                    error.kind,
                    PlanErrorKind::ThreadPilotMissing
                        | PlanErrorKind::InsufficientFluteLength
                        | PlanErrorKind::HolePartCollision
                )
            {
                NextPlanError::Pipeline {
                    linear_lead_proven: false,
                    stage: format!("{:?}", error.stage),
                    message: error.message.clone(),
                    source: Box::new(error),
                }
            } else {
                NextPlanError::Strategy {
                    operation: error.op.0,
                    stage: format!("{:?}", error.stage),
                    location: error.location.map(|point| point.to_array()),
                    message: error.message,
                }
            }
        };
        let cycle_transfer_floor_point = transfer_floor
            .map(|retract| chart.lift(Point2::ZERO, retract).map(|lifted| lifted.point))
            .transpose()
            .map_err(|error| invalid(error.to_string()))?;
        let mut link_options = LinkOptions {
            clearance: chipwise_camcore::link::ClearanceOptions {
                surface: clearance_choice,
                cycle_transfer_floor_point,
                ..Default::default()
            },
            schedule: chipwise_camcore::link::ScheduleOptions {
                ordering: OrderingMode::AsGiven,
                ..Default::default()
            },
            stock: chipwise_camcore::link::StockOptions {
                allow_rapids_inside_stock_bound: true,
                ..Default::default()
            },
            transfers: chipwise_camcore::link::TransferOptions {
                // A milled hole pattern moves between its holes inside one
                // pass. Those moves are rapids where they are proved clear.
                rapid_air_links: true,
                ..Default::default()
            },
            ..Default::default()
        };
        drop(prepare);
        let scene_error = |failure: chipwise_chain::Failure| match failure.plan_error {
            Some(error) => to_next_error(*error),
            None => NextPlanError::Strategy {
                operation: operation.id().to_owned(),
                stage: format!("{:?}", failure.stage),
                location: None,
                message: failure.detail,
            },
        };
        let selection_timer = timing::stage("hole mouth selection");
        let selected = if matches!(selection.target, Target::WholePart)
            && selection.containment.is_empty()
            && !selection
                .avoid
                .iter()
                .any(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
        {
            vec![true; candidates.len()]
        } else {
            input
                .chain
                .with_input(&op, link_options.clone(), |env_input| {
                    chipwise_chain::with_planning_environment_with_backend(
                        &op,
                        env_input,
                        input.contact_backend,
                        |op, env, _| select_hole_mouths(op, env, &mouth_coordinates),
                    )
                    .map(|(selected, _)| selected)
                    .map_err(scene_error)
                })?
        };
        drop(selection_timer);
        if let Some((_, mouth)) = incompatible.iter().find(|(index, _)| selected[*index]) {
            return Err(NextPlanError::Strategy {
                operation: operation.id().to_owned(),
                stage: "Selection".into(),
                location: Some(mouth.to_array()),
                message: if kind == HoleKind::Bore {
                    "Select a cutter smaller than every selected bore after wall allowance.".into()
                } else {
                    "The selected drill does not fit every selected hole. Use separate toolpaths for different drill sizes.".into()
                },
            });
        }
        let selected: Vec<_> = candidates
            .into_iter()
            .zip(selected)
            .filter_map(|((hole, _, hand, bore_volume, backing), selected)| {
                selected.then_some((hole, hand, bore_volume, backing))
            })
            .collect();
        if threading {
            let hand = resolve_thread_hand(
                selected.iter().filter_map(|(_, hand, ..)| *hand),
                requested_hand,
                tool_hand,
                kind == HoleKind::Tapping,
            )
            .map_err(invalid)?;
            if let Some(settings) = &mut thread_mill {
                settings.left_hand = hand == ThreadHand::Left;
                settings.top_down = requested_top_down.unwrap_or(settings.left_hand);
            }
        }
        strategy.thread_mill = thread_mill;
        strategy.holes = selected.iter().map(|(hole, ..)| *hole).collect();
        if thread_mill.is_some() {
            // Centreline approaches share the drilled pilot with the head.
            // Reserve half its nominal radial clearance for the stock check.
            link_options.stock.margin = strategy
                .holes
                .iter()
                .map(|hole| (hole.diameter_mm - tool_diameter) / 4.0)
                .filter(|margin| *margin > 0.0)
                .fold(link_options.stock.margin, f64::min);
            let minimum = tool["min_pitch_mm"].as_f64().unwrap_or(0.0);
            let maximum = tool["max_pitch_mm"].as_f64().unwrap_or(f64::INFINITY);
            for hole in &strategy.holes {
                if let Some(thread) = hole.thread
                    && !(minimum..=maximum).contains(&thread.pitch_mm)
                {
                    return Err(NextPlanError::Strategy {
                        operation: operation.id().to_owned(),
                        stage: "Validate".into(),
                        location: Some(hole.mouth.to_array()),
                        message: "The thread pitch is outside the cutter's pitch range.".into(),
                    });
                }
            }
        }
        let mut cylinders: Vec<_> = selected
            .iter()
            .flat_map(|(_, _, bores, _)| bores.iter().copied())
            .collect();
        cylinders.extend(selected.iter().filter_map(|(hole, ..)| {
            let thread = hole.thread?;
            if hole.axis.angle_to(&axis) > 1e-4 {
                return None;
            }
            // A tap's lead cuts partial threads past the full-form length.
            let lead = if kind == HoleKind::Tapping {
                strategy.tap_lead_mm.unwrap_or(thread.pitch_mm)
            } else {
                0.0
            };
            RemovalCylinder::new(
                hole.mouth,
                axis,
                thread.depth_mm + lead,
                thread.major_diameter_mm / 2.0,
            )
        }));
        let authorized_removal = RemovalVolumes::from_cylinders(cylinders);
        let mut blocked = Vec::new();
        let planned = input.chain.with_input(&op, link_options, |env_input| {
            for (hole, (_, _, _, backing)) in strategy.holes.iter_mut().zip(&selected) {
                if let Some(extra) = backing {
                    let depth = bore_material_depth(
                        env_input.stock,
                        &resolved.frame,
                        hole,
                        radial_stock,
                        env_input.tolerance.total(),
                    )
                    .map_err(invalid)?;
                    hole.tip_depth_mm = Some(depth + extra);
                }
            }
            chipwise_chain::with_permitted_removal_with_backend(
                &op,
                env_input,
                &authorized_removal,
                input.contact_backend,
                |op, env, linker| {
                    let _timer = timing::stage("hole strategy");
                    strategy.preview(op, env, linker, &mut blocked)
                },
            )
            .map(|(planned, _)| planned)
            .map_err(|failure| {
                if let Some(error) = failure.plan_error.as_deref()
                    && let Some(refusal) = breakthrough_refusal(error, &strategy, &input)
                {
                    return refusal;
                }
                scene_error(failure)
            })
        })?;
        // A drill's tip travels past the depth its full diameter reaches. A
        // through hole that full diameter does not reach the exit of is left
        // short, as a depth limited above a fixture leaves it, and says so.
        let leftovers = short_through_hole_readouts(
            &strategy.short_through_holes(&op, input.job().finish_tolerance_mm()),
            input.resolved_setup,
        );
        let execution = strategy
            .drill_depths(&op)
            .map(|(tip, full)| super::OperationExecution {
                readouts: json!({"drillDepths": {"tipTravelMm": tip, "fullDiameterMm": full,
                    "leftovers": leftovers}}),
                notes: Vec::new(),
            });
        let preview_diagnostic = blocked.iter().find_map(|(_, _, error)| {
            breakthrough_refusal(error, &strategy, &input)
                .map(|error| error.diagnostic(input.resolved_setup))
        });
        let mut collisions = Vec::new();
        for (span, item, error) in blocked {
            let (
                PlanErrorKind::HoleFixtureCollision {
                    fixture, fraction, ..
                },
                Some(at),
            ) = (&error.kind, error.location)
            else {
                return Err(to_next_error(error));
            };
            collisions.push(chipwise_camcore::pipeline::PathCollision::new(
                span,
                item,
                *fraction,
                at,
                format!("The tool contacts fixture {fixture}."),
                error.finding(),
            ));
        }
        Ok(PlannedOperation {
            collisions,
            preview_diagnostic,
            path: planned.path,
            hole_notes: planned.notes,
            omitted: planned.omitted,
            authorized_removal,
            spindle_rpm: Some(rpm),
            execution,
            ..Default::default()
        })
    }
}

/// The planes a hole cycle moves between, from the operation's heights.
struct CycleLevels {
    /// The plane the tool starts from and returns to between holes.
    initial: Option<f64>,
    r_plane: Option<RPlane>,
    /// The lowest level for moves between holes, when the cycles feed from
    /// an R plane below it.
    transfer_floor: Option<f64>,
}

impl CycleLevels {
    /// As in Fusion, a cycle feeds from the feed height, its R plane, and
    /// returns between holes to the retract height. Without a feed height
    /// the retract height is the R plane and `clearance` the initial plane.
    fn read(heights: Option<&Resolved>, clearance: Option<f64>) -> Self {
        let level = |slot| heights.and_then(|h| h.get(slot));
        let feed_height = level(Slot::Feed).filter(|level| *level != Level::Disabled);
        let retract = level(Slot::Retract).and_then(Level::at);
        let r_plane = match feed_height.or(level(Slot::Retract)) {
            Some(Level::At(level)) => Some(RPlane::Level(level)),
            Some(Level::Hole {
                anchor: HoleAnchor::Top,
                offset,
            }) => Some(RPlane::AboveMouth(offset)),
            _ => None,
        };
        match feed_height {
            Some(_) => Self {
                initial: retract.or(clearance),
                r_plane,
                transfer_floor: retract,
            },
            None => Self {
                initial: clearance,
                r_plane,
                transfer_floor: None,
            },
        }
    }
}

fn breakthrough_refusal(
    error: &PlanError,
    strategy: &Holes,
    input: &NextPlanInput<'_>,
) -> Option<NextPlanError> {
    let PlanErrorKind::HoleFixtureCollision {
        fixture,
        contact_at,
        bottom,
        lift_mm,
        ..
    } = &error.kind
    else {
        return None;
    };
    if strategy.kind != HoleKind::Drilling {
        return None;
    }
    // Breakthrough and the lift to clear the fixture refer to the full
    // commanded depth, even when clearance failed earlier in the stroke.
    let tip = *bottom;
    let axis = strategy.axis.get();
    let to_setup = crate::plan::setup_transform(input.resolved_setup).ok()?;
    // What lies under the part starts at the surface it rests on.
    let stock_bottom = crate::fixtures::held_stock(input.resolved_setup).ok()?.min[2];
    if to_setup(contact_at.to_array())[2] > stock_bottom + 1e-6
        || to_setup(tip.to_array())[2] >= stock_bottom
        // A tip below the surface the part rests on breaks through, whether
        // or not the model names the hole as through.
        || !strategy.holes.iter().any(|hole| {
            let travel = hole.mouth - tip;
            travel.cross(axis).length() <= 1e-6 && travel.dot(axis) >= hole.depth_mm - 1e-6
        })
    {
        return None;
    }
    let to_operation = crate::plan::setup_transform(input.operation_setup).ok()?;
    let depth_limit_z_mm = lift_mm.and_then(|lift| {
        let limit = ((to_operation(tip.to_array())[2] + lift) * 100.0).ceil() / 100.0;
        // A depth override applies to every hole in the operation. Only offer
        // it when all holes still have positive travel and none is deepened.
        strategy
            .holes
            .iter()
            .all(|hole| {
                let mouth = to_operation(hole.mouth.to_array())[2];
                hole.tip_depth_mm
                    .is_some_and(|depth| limit >= mouth - depth)
                    && limit + strategy.axial_stock_mm < mouth
            })
            .then_some(limit)
    });
    // Raising the stock on parallels clears the vise base under it: by the
    // lift along a drill square to the setup, and for a tilted drill by as
    // far as its tip goes below the top of the base.
    let raise_mm = (fixture == environment::VISE_BASE && input.resolved_setup["vise"].is_object())
        .then(|| {
            let square = environment::operation_frame(input.resolved_setup)
                .is_ok_and(|(_, setup_axis)| setup_axis.angle_to(&strategy.axis) < 1e-9);
            if square {
                *lift_mm
            } else {
                let gap = input.resolved_setup["vise"]["underStockClearance"]
                    .as_f64()
                    .unwrap_or(0.);
                Some(stock_bottom - gap - to_setup(tip.to_array())[2] + 0.01)
            }
        })
        .flatten();
    Some(NextPlanError::BreakthroughFixture {
        operation: error.op.0.clone(),
        location: tip.to_array(),
        fixture: fixture.clone(),
        raise_mm,
        depth_limit_z_mm,
    })
}

/// One stock-left readout per through hole a drill leaves short, at the
/// depth its full diameter stops, in setup coordinates.
fn short_through_hole_readouts(short: &[(Hole, f64)], setup: &Value) -> Vec<Value> {
    let Ok(to_setup) = crate::plan::setup_transform(setup) else {
        return Vec::new();
    };
    short
        .iter()
        .enumerate()
        .map(|(index, (hole, full))| {
            let name = format!("Drilled hole {}", index + 1);
            let stop = hole.mouth - hole.axis.get() * *full;
            let xyz = to_setup(stop.to_array());
            let remaining = hole.depth_mm - full;
            let diameter = hole.diameter_mm;
            // A hole left short is a part not finished: a warning, located
            // where the full diameter stops (ux40 r2 S10).
            json!({
                "name": name, "xyz": xyz, "diameterMm": diameter, "remainingMm": remaining,
                "severity": "warning",
                "text": format!("{name} (Ø{diameter:.2} mm) is not drilled through; it stops {remaining:.2} mm above the exit. Raise the part on parallels or relieve the fixture under it to drill through."),
            })
        })
        .collect()
}

pub(crate) fn hole_notes(notes: &[HoleNote]) -> Value {
    Value::Array(notes.iter().map(|note| match note {
        HoleNote::AxisMismatch { mouth } => json!({"kind":"axis_mismatch", "location":mouth.to_array(), "message":"Hole axis requires a different setup."}),
        HoleNote::AlreadyCleared { mouth } => json!({"kind":"already_cleared", "location":mouth.to_array(), "message":"Incoming stock is already clear at this hole."}),
    }).collect())
}

fn regions(geometry: &Value) -> impl Iterator<Item = &Value> {
    geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice)
        .iter()
}

/// Fixed-axis drill envelopes below the blank in the owning setup frame.
pub(crate) fn breakthroughs(
    operation: &Operation,
    geometry: &Value,
    tool: &Value,
    setup: &Value,
    tolerance: f64,
) -> Option<Vec<DrillBreakthrough>> {
    let stock_bottom = setup["stock"]["min"][2].as_f64()?;
    let part_bottom = setup["part_bounds"]["min"][2].as_f64();
    let diameter = tool["diameter"].as_f64()?;
    let operation = PlanOperation::unrecorded(operation);
    let point_angle = tool["point_angle"].as_f64().map(f64::to_radians);
    let breakthrough = optional_number(operation, &params::BREAKTHROUGH)
        .ok()?
        .unwrap_or(1.0);
    let axial_stock = axial_stock(operation).ok()?;
    let heights = heights::resolve_for(operation.kind(), operation.overrides(), setup).ok()?;
    let drills = regions(geometry)
        .filter(|group| !group["refusal"].is_string())
        .filter_map(|group| {
            let dimensions = Dimensions::read(
                group,
                operation,
                HoleKind::Drilling,
                stock_bottom,
                part_bottom,
                diameter,
                point_angle,
                breakthrough,
                heights.as_ref(),
            )
            .ok()?;
            let tip_z = dimensions.top - dimensions.tip_depth? + axial_stock;
            if !dimensions.through
                || tip_z > stock_bottom
                || !dimensions
                    .tool_fits(operation, HoleKind::Drilling, diameter, tolerance)
                    .ok()?
            {
                return None;
            }
            Some((group["centers"].as_array()?, tip_z))
        })
        .flat_map(|(centers, tip_z)| {
            centers.iter().filter_map(move |center| {
                Some(DrillBreakthrough {
                    center: [center[0].as_f64()?, center[1].as_f64()?],
                    radius: diameter / 2.0,
                    tip_z,
                })
            })
        })
        .collect();
    Some(drills)
}

fn kind(operation: PlanOperation<'_>, tool: &Value) -> Result<HoleKind, String> {
    let tool_type = tool["type"].as_str();
    let hole_method = crate::operation_targets::requested_hole_process(
        operation.kind(),
        operation.method(),
        operation.overrides().get("hole_method"),
    )?;
    let drill = || -> Result<HoleKind, String> {
        if tool_type == Some("drill") {
            Ok(HoleKind::Drilling)
        } else {
            Err("Select a drill for this holemaking process.".into())
        }
    };
    let bore = || -> Result<HoleKind, String> {
        if tool_type == Some("end_mill") {
            Ok(HoleKind::Bore)
        } else if operation.kind() == OpKind::Counterbore && tool_type == Some("counterbore") {
            Err("A piloted counterbore requires a verified pilot. Select a smaller flat end mill for the seat.".into())
        } else {
            Err("Select a flat end mill for helical boring.".into())
        }
    };
    Ok(match operation.kind() {
        OpKind::Spot => HoleKind::SpotDrill,
        OpKind::Thread => HoleKind::ThreadMill,
        // Only rigid tapping is implemented. Other holders never fall back to it.
        OpKind::Tap => {
            crate::job::validate_tap_mode(operation)?;
            HoleKind::Tapping
        }
        OpKind::Counterbore | OpKind::Bore => bore()?,
        OpKind::Reaming => HoleKind::Reaming,
        OpKind::Drilling => drill()?,
        OpKind::Holes => match hole_method {
            Some("drill") => drill()?,
            Some("bore") => bore()?,
            Some(method) => return Err(format!("Unsupported hole process {method}.")),
            None if tool_type == Some("drill") => drill()?,
            None => bore()?,
        },
        _ => return Err(format!("Unsupported hole operation {}", operation.kind())),
    })
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
        .or_else(|| param.get(operation.calculated()))
        .filter(|value| !value.is_null())
}

fn optional_number(
    operation: PlanOperation<'_>,
    param: &Param<f64>,
) -> Result<Option<f64>, String> {
    parameter(operation, param)
        .map(|value| {
            param
                .decode(Some(value))
                .ok_or_else(|| format!("Supply a finite {}.", param.key()))
        })
        .transpose()
}

fn thread_choice(
    operation: PlanOperation<'_>,
    param: &Param<str>,
    normal: &str,
    alternate: &str,
) -> Result<Option<bool>, String> {
    // Automatic settings shown with the job may come from the first region.
    // Resolve defaults after selection using all the selected thread hands.
    let overrides = operation.overrides();
    let native = param.get(overrides).filter(|value| !value.is_null());
    let client = param.get_client(overrides).filter(|value| !value.is_null());
    if let (Some(native), Some(client)) = (native, client)
        && native != client
    {
        return Err(format!("Conflicting values for {}.", param.key()));
    }
    let value = native
        .or(client)
        .or_else(|| {
            let resolved = param.get(operation.params())?;
            (resolved["source"] != "auto")
                .then(|| resolved.get("value"))
                .flatten()
        })
        .or_else(|| param.get(operation.calculated()));
    match value
        .filter(|value| !value.is_null())
        .map(|value| param.decode(Some(value)))
    {
        None => Ok(None),
        Some(Some(name)) if name == normal => Ok(Some(false)),
        Some(Some(name)) if name == alternate => Ok(Some(true)),
        _ => Err(format!(
            "Supply {normal} or {alternate} for {}.",
            param.key()
        )),
    }
}

fn resolve_thread_hand(
    targets: impl Iterator<Item = ThreadHand>,
    requested: Option<ThreadHand>,
    tool: Option<ThreadHand>,
    rigid_tap: bool,
) -> Result<ThreadHand, String> {
    let mut specified = None;
    for hand in targets {
        if hand == ThreadHand::Conflicting || specified.is_some_and(|previous| previous != hand) {
            return Err(
                "Select holes with one specified thread hand per machining operation.".into(),
            );
        }
        specified = Some(hand);
    }
    let hand = specified
        .or(requested)
        .or(tool)
        .unwrap_or(ThreadHand::Right);
    if requested.is_some_and(|requested| requested != hand) {
        return Err("The requested thread hand conflicts with the specified thread.".into());
    }
    if tool.is_some_and(|tool| tool != hand) {
        return Err("The selected cutter's thread hand conflicts with the operation.".into());
    }
    if rigid_tap && hand != ThreadHand::Right {
        return Err("This rigid tapping cycle requires a right-hand thread and tap.".into());
    }
    Ok(hand)
}

fn thread_mill_parameters(
    operation: PlanOperation<'_>,
    tool: &Value,
) -> Result<ThreadMill, String> {
    let passes = |param: &Param<usize>, default| {
        parameter(operation, param).map_or(Ok(default), |value| {
            param
                .decode(Some(value))
                .ok_or_else(|| format!("Supply a whole number for {}.", param.key()))
        })
    };
    let form = match tool["thread_form"].as_str() {
        Some("single_point") => ThreadMillForm::SinglePoint,
        Some("multi_form") => ThreadMillForm::MultiForm,
        None if tool["pitch_mm"].is_number() => ThreadMillForm::MultiForm,
        None => ThreadMillForm::SinglePoint,
        Some(_) => return Err("Choose a single_point or multi_form thread mill.".into()),
    };
    Ok(ThreadMill {
        radial_passes: passes(&params::RADIAL_PASSES, 1)?,
        spring_passes: passes(&params::THREAD_SPRING_PASSES, 0)?,
        top_down: false,
        left_hand: false,
        form,
    })
}

fn cycle_parameters(
    operation: PlanOperation<'_>,
    kind: HoleKind,
    peck: Option<f64>,
    chip_break: Option<f64>,
    dwell: Option<f64>,
) -> Result<(Option<f64>, Option<f64>, Option<f64>, bool), String> {
    let cycle = parameter(operation, &params::CYCLE).unwrap_or(&Value::Null);
    let name = if cycle.is_null() {
        "auto".into()
    } else {
        params::CYCLE
            .decode(Some(cycle))
            .ok_or("Supply a cycle name such as G81 or G83.")?
            .to_ascii_lowercase()
    };
    let drill = kind == HoleKind::Drilling;
    let drills = matches!(kind, HoleKind::SpotDrill | HoleKind::Drilling);
    let bores = kind == HoleKind::Reaming;
    let peck_method = drill && operation.method() == Some("peck");
    let require =
        |value: Option<f64>, label| value.ok_or_else(|| format!("{cycle} requires {label}."));
    match name.as_str() {
        "auto" if peck_method && dwell.is_none() && chip_break.is_none() => Ok((
            Some(peck.ok_or("Peck drilling requires a positive peck distance.")?),
            None,
            None,
            false,
        )),
        "auto" if peck_method => {
            Err("Peck drilling does not use dwell or implicit chip-break lift.".into())
        }
        "auto"
            if kind == HoleKind::Bore
                && (peck.is_some() || chip_break.is_some() || dwell.is_some()) =>
        {
            Err("Helical boring does not use peck, chip-break lift or dwell.".into())
        }
        "auto" => Ok((
            peck.filter(|_| drill && dwell.is_none()),
            chip_break,
            dwell,
            false,
        )),
        "g81" | "drill" if drills && !peck_method => Ok((None, None, None, false)),
        "g82" | "dwell" if drills && !peck_method => {
            Ok((None, None, Some(require(dwell, "dwell seconds")?), false))
        }
        "g83" | "peck" if drill => Ok((Some(require(peck, "a peck distance")?), None, None, false)),
        "g73" | "chip_break" if drill => Ok((
            Some(require(peck, "a peck distance")?),
            Some(chip_break.unwrap_or(0.254)),
            None,
            false,
        )),
        "g85" | "bore" if bores => Ok((None, None, None, false)),
        "g86" | "bore_stop" if bores => Ok((None, None, None, true)),
        "g89" | "bore_dwell" if bores => {
            Ok((None, None, Some(require(dwell, "dwell seconds")?), false))
        }
        "g84" if operation.kind() == OpKind::Tap => Err(crate::job::G84_MIGRATION.into()),
        "g33.1" | "rigid_tap" if matches!(kind, HoleKind::Tapping) => Ok((None, None, None, false)),
        _ => Err(format!(
            "Cycle {cycle} does not apply to {}.",
            operation.kind()
        )),
    }
}

/// Read the far side of the remaining stock in the operation frame. A
/// through pilot may end at a wider feature that has yet to be machined.
/// Stay inside the swept disk by the stock's transverse uncertainty so a
/// neighbouring wall cannot extend the cut. Keep the centre and annulus
/// even if an earlier drill already cleared the centre.
fn bore_material_depth(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    hole: &Hole,
    radial_stock: f64,
    tolerance: f64,
) -> Result<f64, String> {
    let uncertainty = stock.sampling_error();
    let radius = hole.diameter_mm / 2. - radial_stock - uncertainty;
    if !radius.is_finite() || radius <= 0. || uncertainty < 0. {
        return Err("The incoming stock resolution cannot locate this bore's exit.".into());
    }
    let reverse = |origin| {
        PlaneFrame::from_axes(
            origin,
            frame.apply_unit(UnitIn::new(Unit3::X)).into_inner(),
            frame.apply_unit(UnitIn::new(-Unit3::Y)).into_inner(),
            1e-9,
        )
        .map_err(|e| e.to_string())
    };
    let pitch = stock.sampling_pitch().unwrap_or(tolerance).max(tolerance);
    let side = ((2. * radius / pitch).ceil() as usize | 1).max(9);
    let grid = Grid2::new(
        Aabb2 {
            min: Vec2::splat(-radius),
            max: Vec2::splat(radius),
        },
        [side, side],
    )
    .map_err(|e| e.to_string())?;
    let failure = |e| format!("Could not locate the bore exit in the incoming stock. {e}");
    let Some(depth) = stock
        .top_within(&reverse(hole.mouth)?, grid, Point2::ZERO, radius)
        .map_err(failure)?
    else {
        return Ok(hole.depth_mm);
    };
    if !depth.is_finite() {
        return Err("Invalid stock height at the bore exit.".into());
    }
    // A face machined exactly to the modeled exit can still report the
    // boundary of its last stock cell. Ask whether any stock stands beyond
    // the actual exit plane. Along a stock axis this tests the axial rays
    // themselves, so a backing thinner than a cell still counts.
    if depth > hole.depth_mm && depth <= hole.depth_mm + uncertainty {
        let axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner().get();
        let exit = reverse(hole.mouth - axis * hole.depth_mm)?;
        let backing = stock
            .section_above(&exit, Some(grid.domain()), pitch)
            .map_err(failure)?;
        if backing.region.signed_clearance(Point2::ZERO) <= -radius {
            return Ok(hole.depth_mm);
        }
    }
    Ok(depth.max(hole.depth_mm))
}

struct Dimensions {
    top: f64,
    depth: f64,
    diameter: f64,
    through: bool,
    thread_pitch: Option<f64>,
    thread: Option<Thread>,
    thread_pilot: bool,
    tip_depth: Option<f64>,
    backing_allowance: Option<f64>,
}

impl Dimensions {
    fn read(
        group: &Value,
        operation: PlanOperation<'_>,
        kind: HoleKind,
        stock_bottom: f64,
        part_bottom: Option<f64>,
        tool_diameter: f64,
        point_angle: Option<f64>,
        breakthrough: f64,
        heights: Option<&Resolved>,
    ) -> Result<Self, String> {
        let top = group["top_z"]
            .as_f64()
            .ok_or("Hole geometry needs a mouth level.")?;
        let spot = matches!(kind, HoleKind::SpotDrill);
        let drill = matches!(kind, HoleKind::Drilling);
        let feature_through = group["bottom"] == "through" || group["through"] == true;
        let diameter = group["major"]
            .as_f64()
            .or_else(|| group["diameter"].as_f64())
            .ok_or("Hole geometry needs a diameter.")?;
        let floor = group["bottom_z"]
            .as_f64()
            .or_else(|| group["floor_z"].as_f64());
        let depth = if spot {
            diameter
        } else {
            top - floor.ok_or("Hole geometry needs a bottom level.")?
        };
        let selected_floor = match heights.and_then(|h| h.get(Slot::Bottom)) {
            Some(Level::At(z)) => Some(z),
            Some(Level::Hole { anchor, offset }) => {
                let base = match anchor {
                    HoleAnchor::Top => top,
                    HoleAnchor::Bottom => floor.ok_or("Hole geometry needs a bottom level.")?,
                };
                if base + offset >= top - 1e-9 {
                    return Err("The bottom height is at or above this hole's top.".into());
                }
                Some(base + offset)
            }
            _ => explicit_number(operation, &params::FLOOR_Z)?,
        };
        let thread_pitch = group["pitch"].as_f64();
        let thread = if matches!(kind, HoleKind::Tapping | HoleKind::ThreadMill)
            && (group["thread_depth_mm"].is_number() || kind == HoleKind::ThreadMill)
        {
            let pitch_mm = thread_pitch.ok_or("Recognized thread geometry needs a pitch.")?;
            if explicit_number(operation, &params::PITCH)?
                .is_some_and(|requested| (requested - pitch_mm).abs() > 1e-6)
            {
                return Err("The requested pitch differs from the recognized thread pitch.".into());
            }
            let length = group["thread_depth_mm"].as_f64().unwrap_or(depth);
            let depth_mm = selected_floor.map_or(length, |floor| top - floor);
            if depth_mm <= 0.0 || depth_mm > length + 1e-6 {
                return Err("The selected depth is outside the recognized thread length.".into());
            }
            Some(Thread {
                major_diameter_mm: diameter,
                depth_mm,
                pitch_mm,
            })
        } else {
            None
        };
        let diameter = if thread.is_some() {
            group["start_diameter"]
                .as_f64()
                .ok_or("Recognized thread geometry needs a pilot diameter.")?
        } else {
            diameter
        };
        let through = feature_through
            && selected_floor
                .zip(floor)
                .is_none_or(|(selected, exit)| selected <= exit);
        let explicit_tip = explicit_number(operation, &params::DEPTH_Z)?;
        let bore_exit = if kind == HoleKind::Bore {
            BoreExit::new(
                heights.and_then(|h| h.drill_tip_through_bottom),
                heights.and_then(|h| h.break_through_depth),
                breakthrough,
            )
        } else {
            BoreExit::Automatic(breakthrough)
        };
        if !matches!(bore_exit, BoreExit::Automatic(_)) {
            if explicit_tip.is_some() {
                return Err("Choose either a bore tip depth or a breakthrough setting.".into());
            }
            if axial_stock(operation)? != 0. {
                return Err(
                    "Remove axial stock to leave before setting the bore breakthrough.".into(),
                );
            }
        }
        let mut backing_allowance = None;
        if let BoreExit::Through(extra) = bore_exit {
            if !feature_through {
                return Err(
                    "Bore breakthrough requires a through hole at every selected location.".into(),
                );
            }
            if selected_floor
                .zip(floor)
                .is_some_and(|(selected, exit)| selected != exit)
            {
                return Err(
                    "Bore breakthrough requires the bottom at each hole's modeled exit.".into(),
                );
            }
            if group["exit_clear_mm"].is_null() {
                if floor.is_some_and(|z| z > stock_bottom) {
                    backing_allowance = Some(extra);
                }
            } else {
                let room = group["exit_clear_mm"]
                    .as_f64()
                    .filter(|clear| clear.is_finite() && *clear >= 0.)
                    .map(crate::cutting::exit_room)
                    .ok_or("Invalid clearance below the bore.")?;
                if extra > room + 1e-9 {
                    return Err(format!(
                        "The bore needs {extra:.3} mm below the hole but only {room:.3} mm is clear."
                    ));
                }
            }
        }
        let depth = selected_floor.map_or(depth, |floor| top - floor);
        let mut tip_depth = explicit_tip.map(|tip| top - tip);
        let tip_length = point_angle.map_or(0.0, |angle| tool_diameter / 2.0 / (angle / 2.0).tan());
        let mut depth = depth;
        if tip_depth.is_none() && drill && !through && selected_floor.is_none() {
            let limit = match group["bottom"].as_str() {
                Some("drill_point") => group["tip_limit_z"].as_f64(),
                Some("flat" | "unknown") | None => floor,
                _ => None,
            };
            if let Some(limit) = limit {
                tip_depth = Some((depth + tip_length).min(top - limit.max(stock_bottom)));
            }
        }
        if tip_depth.is_none() && through && drill {
            let exit = top - depth;
            let room = crate::cutting::through_drill_room(
                exit,
                group["exit_clear_mm"].as_f64(),
                stock_bottom,
                part_bottom,
            );
            tip_depth = Some(depth + (tip_length + breakthrough).min(room));
        } else if tip_depth.is_none()
            && through
            && !matches!(
                kind,
                HoleKind::SpotDrill | HoleKind::Tapping | HoleKind::ThreadMill
            )
        {
            let end = top - depth;
            let clearance = group["exit_clear_mm"].as_f64();
            let extra = bore_exit.travel(end, clearance, stock_bottom);
            if clearance.is_some() || !matches!(bore_exit, BoreExit::Automatic(_)) {
                tip_depth = Some(depth + extra);
            } else {
                depth += extra;
            }
        }
        if let Some(Level::Chamfer {
            diameter: by_diameter,
            value,
            offset,
        }) = heights.and_then(|h| h.get(Slot::Bottom))
        {
            if point_angle.is_none() || !matches!(kind, HoleKind::SpotDrill | HoleKind::Drilling) {
                return Err("A chamfer depth needs a pointed spot drill or drill.".into());
            }
            let wanted = if by_diameter {
                value
            } else {
                diameter + 2.0 * value
            };
            if wanted > tool_diameter + 1e-9 {
                return Err(format!(
                    "The chamfer needs a {wanted:.3} mm diameter, wider than the {tool_diameter:.3} mm tool."
                ));
            }
            if by_diameter && wanted <= diameter {
                return Err(format!(
                    "The chamfer diameter must be larger than the {diameter:.3} mm hole."
                ));
            }
            // The point's length scales with diameter: reuse the full tool's tip length.
            let tip = wanted * tip_length / tool_diameter - offset;
            if tip <= 0.0 {
                return Err("The chamfer depth offset lifts the tip above the hole top.".into());
            }
            tip_depth = Some(tip);
        }
        if let Some(tip_through) = heights
            .and_then(|h| h.drill_tip_through_bottom)
            .filter(|_| drill)
        {
            // A blind hole has nothing to break through unless one is asked for.
            let extra = if tip_through {
                tip_length
                    + heights
                        .and_then(|h| h.break_through_depth)
                        .unwrap_or(if through { breakthrough } else { 0.0 })
            } else {
                0.0
            };
            let tip = depth + extra;
            let tip_z = top - tip;
            if through {
                let room = crate::cutting::through_drill_room(
                    top - depth,
                    group["exit_clear_mm"].as_f64(),
                    stock_bottom,
                    part_bottom,
                );
                if extra > room + 1e-9 {
                    return Err(format!(
                        "The drill tip needs {extra:.3} mm below the hole but only {room:.3} mm is clear."
                    ));
                }
            } else if let Some(limit) = floor
                && tip_z < limit - 1e-6
            {
                return Err(
                    "Drill tip through bottom would cut below this blind hole's floor. Raise the bottom height.".into(),
                );
            }
            tip_depth = Some(tip);
        }
        Ok(Self {
            top,
            backing_allowance,
            depth,
            diameter,
            through,
            thread_pitch,
            thread,
            thread_pilot: group["thread"]["optional_thread"] != true
                && group["thread"]["start_diameter"]
                    .as_f64()
                    .is_some_and(|pilot| (pilot - diameter).abs() < 1e-6),
            tip_depth,
        })
    }

    fn compatible(&self, kind: HoleKind, tool: f64, tolerance: f64) -> bool {
        let gap = self.diameter - tool;
        match kind {
            HoleKind::SpotDrill => true,
            HoleKind::Drilling if self.thread_pilot => gap.abs() <= 0.035_f64.min(tolerance),
            HoleKind::Drilling | HoleKind::Reaming => {
                (-1e-8..=0.05_f64.min(tolerance)).contains(&gap)
            }
            HoleKind::Tapping => self.thread.map_or(gap.abs() <= 1e-6, |thread| {
                (thread.major_diameter_mm - tool).abs() <= 1e-6
            }),
            HoleKind::ThreadMill => self.thread.is_some(),
            HoleKind::Counterbore | HoleKind::Bore => gap >= -1e-8,
        }
    }

    fn tool_fits(
        &self,
        operation: PlanOperation<'_>,
        kind: HoleKind,
        diameter: f64,
        tolerance: f64,
    ) -> Result<bool, String> {
        Ok(self.compatible(kind, diameter, tolerance)
            || kind == HoleKind::Drilling
                && self.diameter > diameter
                && optional_number(operation, &params::PILOT_DIAMETER)?
                    .is_some_and(|pilot| (pilot - diameter).abs() <= 1e-6))
    }
}

fn explicit_number(
    operation: PlanOperation<'_>,
    param: &Param<f64>,
) -> Result<Option<f64>, String> {
    if operation.overrides().contains_key(param.key()) {
        optional_number(operation, param)
    } else {
        Ok(None)
    }
}

fn axial_stock(operation: PlanOperation<'_>) -> Result<f64, String> {
    Ok(optional_number(operation, &params::LEAVE_FLOORS)?
        .or(optional_number(operation, &params::STOCK_TO_LEAVE)?)
        .unwrap_or(0.0))
}

fn selection(operation: PlanOperation<'_>) -> Result<Selection, String> {
    let mut select: Selection = operation
        .overrides()
        .get(params::SELECTION.key())
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(|error| format!("Invalid hole selection: {error}"))?
        .unwrap_or_default();
    if matches!(select.target, Target::WholePart)
        && let Some(targets) = &operation.targets()
        && !targets.faces.is_empty()
    {
        let faces = targets
            .faces
            .iter()
            .map(|&id| {
                u32::try_from(id)
                    .map(FaceId)
                    .map_err(|_| "A picked face is outside the part.".to_owned())
            })
            .collect::<Result<_, _>>()?;
        select.target = Target::Faces(faces);
    }
    Ok(select)
}

fn hole_features(part: &crate::Part) -> BTreeMap<&str, &Value> {
    part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == "holes")
        .filter_map(|feature| Some((feature["id"].as_str()?, feature)))
        .collect()
}

/// A milled opening stops at its cylindrical wall. Do not include the
/// pilot, a drill point or a breakthrough in the clearance authorization.
fn milled_opening(
    part: &crate::Part,
    mesh: &TriMesh,
    feature: &Value,
    requested: RemovalCylinder,
) -> Option<RemovalCylinder> {
    let model = part.model.as_ref()?;
    let key = feature["id"].as_str()?;
    let ids: Vec<_> = model
        .feature_faces(key)?
        .iter()
        .filter_map(|&id| {
            let face = model.hole_wall(key, id as usize)?;
            ((face.radius? - requested.radius_mm()).abs() <= 1e-8).then_some(id as usize)
        })
        .collect();
    model.checked_opening(mesh, key, &ids, requested)
}

fn modeled_bore(
    part: &crate::Part,
    mesh: &TriMesh,
    feature: &Value,
    nominal_mouth: Point3,
    nominal_axis: Unit3,
    nominal_diameter: f64,
    nominal_depth: f64,
) -> Vec<RemovalCylinder> {
    // Interrupted bores have separate walls. Never authorize the empty
    // space between them. Verify each analytic cylinder and use that face's
    // actual radius and trimmed axial extent. Programmed stock and depth
    // can change the path only within this same geometric authorization.
    let nominal_floor = nominal_mouth - nominal_axis.get() * nominal_depth;
    let wall = |member: &Value| {
        let id = u32::try_from(member.as_u64()?).ok()?;
        let face = part.analysis["faces"].get(id as usize)?;
        if face["kind"] != "cylinder" || face["id"].as_u64() != Some(u64::from(id)) {
            return None;
        }
        let radius = face["radius"].as_f64()?;
        if (2.0 * radius - nominal_diameter).abs() > 0.001 {
            return None;
        }
        let point = |key| {
            serde_json::from_value::<[f64; 3]>(face[key].clone())
                .ok()
                .map(Point3::from_array)
        };
        let origin = point("origin")?;
        let axis = Unit3::new(point("direction")?)?;
        let axis = if axis.get().dot(nominal_axis.get()) < 0.0 {
            -axis
        } else {
            axis
        };
        if axis.angle_to(&nominal_axis) > 1e-4 {
            return None;
        }
        let (lo, hi) = mesh
            .face_triangle_ranges(FaceId(id))
            .iter()
            .cloned()
            .flatten()
            .filter_map(|index| mesh.triangle(index))
            .flatten()
            .map(|vertex| (vertex - origin).dot(axis.get()))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), axial| {
                (lo.min(axial), hi.max(axial))
            });
        let mouth = origin + axis.get() * hi;
        let floor = origin + axis.get() * lo;
        // The wall must lie on the programmed axis and start at or below the
        // programmed mouth. A stepped hole's narrower wall starts below its
        // mouth, at a counterbore floor, and a through hole's ends at the
        // part while the drill runs on past it. A wall that runs on past the
        // programmed floor, as a through bore cut halfway from each end
        // does, is authorized down to that floor only. Hole recognition
        // rounds the axial step depth to two decimals.
        let along = |point: Point3| (point - nominal_mouth).dot(axis.get());
        let offset = mouth - nominal_mouth;
        let off_axis = (offset - axis.get() * offset.dot(axis.get())).length();
        if off_axis > 0.01 || along(mouth) > 0.01 || hi - lo <= 0.0 {
            return None;
        }
        let runs_on = along(floor) < along(nominal_floor) - 0.01;
        let depth = along(mouth) - along(floor).max(along(nominal_floor));
        let bore = RemovalCylinder::new(mouth, axis, depth, radius)?;
        if runs_on {
            return Some(bore);
        }
        // A drill whose point the model keeps cuts that cone too: authorize
        // the whole modelled opening, which is air in the model just as the
        // bore is, so the drill's point is proven against it and not cell by
        // cell against the faceted cone (#76).
        Some(
            drill_point(part, mesh, feature, origin, axis, lo, radius)
                .and_then(|point| bore.with_point(point))
                .unwrap_or(bore),
        )
    };
    feature["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(wall)
        .take(if feature["record"]["interrupted"] == true {
            usize::MAX
        } else {
            1
        })
        .collect()
}

/// The axial length of the hole's modelled drill point below the bore's
/// floor at `floor` along `axis` from `origin`: a cone face of the feature
/// whose rim meets that floor, whose apex lies on the axis, and whose every
/// vertex lies within the cone from that rim to that apex.
fn drill_point(
    part: &crate::Part,
    mesh: &TriMesh,
    feature: &Value,
    origin: Point3,
    axis: Unit3,
    floor: f64,
    radius: f64,
) -> Option<f64> {
    const EPS: f64 = 0.01;
    feature["faces"].as_array()?.iter().find_map(|member| {
        let id = u32::try_from(member.as_u64()?).ok()?;
        let face = part.analysis["faces"].get(id as usize)?;
        if face["kind"] != "cone" || face["id"].as_u64() != Some(u64::from(id)) {
            return None;
        }
        let vertices: Vec<_> = mesh
            .face_triangle_ranges(FaceId(id))
            .iter()
            .cloned()
            .flatten()
            .filter_map(|index| mesh.triangle(index))
            .flatten()
            .map(|vertex| {
                let delta = vertex - origin;
                let axial = delta.dot(axis.get());
                (axial, (delta - axis.get() * axial).length())
            })
            .collect();
        let (apex, apex_radial) = vertices
            .iter()
            .copied()
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let rim = vertices
            .iter()
            .map(|v| v.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let point = floor - apex;
        (apex_radial <= EPS
            && (rim - floor).abs() <= EPS
            && point > EPS
            && vertices
                .iter()
                .all(|&(axial, radial)| radial <= radius * (axial - apex) / point + EPS))
        .then_some(point)
    })
}

fn feature_axis(
    feature: Option<&Value>,
    setup_axis: Unit3,
    mouth: Point3,
) -> Result<Unit3, String> {
    let Some(feature) = feature else {
        return Ok(setup_axis);
    };
    let record = &feature["record"];
    let axis: [f64; 3] = serde_json::from_value(record["axis"].clone())
        .map_err(|error| format!("Invalid feature axis: {error}"))?;
    let axis = Unit3::new(-Vec3::from_array(axis)).ok_or("Invalid feature axis.")?;
    if record["bottom"] == "through" && axis.get().dot(setup_axis.get()) < -0.99999 {
        let entry: [f64; 3] = serde_json::from_value(record["location"].clone())
            .map_err(|error| format!("Invalid feature entry: {error}"))?;
        // The template resolver may choose the opposite mouth of a plain
        // through feature. Its chosen entry must lie on the far side.
        if (mouth - Point3::from_array(entry)).dot(axis.get()) < -0.001 {
            return Ok(Unit3::new(-axis.get()).ok_or("Invalid reversed feature axis.")?);
        }
    }
    Ok(axis)
}

fn overlaps_faces(faces: &[FaceId], feature: Option<&Value>) -> bool {
    feature
        .and_then(|feature| feature["faces"].as_array())
        .is_some_and(|feature_faces| matches_faces(faces, feature_faces))
}

fn matches_faces(faces: &[FaceId], actual: &[Value]) -> bool {
    faces.iter().any(|id| {
        actual
            .iter()
            .any(|face| face.as_u64() == Some(u64::from(id.0)))
    })
}

fn overlaps_avoid_faces(selection: &Selection, feature: Option<&Value>) -> bool {
    selection.avoid.iter().any(|zone| match &zone.geometry {
        AvoidGeometry::Faces(faces) => overlaps_faces(faces, feature),
        _ => false,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) mod params_tests;

/// The lead a tap's library entry records, in millimetres of tip travel
/// past the last full thread.
fn tool_lead(tool: &Value) -> Result<Option<f64>, String> {
    match tool.get("lead_mm").filter(|lead| !lead.is_null()) {
        None => Ok(None),
        Some(lead) => lead
            .as_f64()
            .filter(|lead| lead.is_finite() && *lead >= 0.0)
            .map(Some)
            .ok_or_else(|| {
                "The tap's lead_mm in the tool library must be a finite length of zero or more."
                    .into()
            }),
    }
}

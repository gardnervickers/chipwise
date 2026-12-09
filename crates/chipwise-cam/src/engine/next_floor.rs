//! Resolve the workbench floor operation and submit it to the job stock chain.

use chipwise_camcore::{
    link::{EntrySelection, EntryStyle, LeadLog, PieceLinkReport},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanErrorKind, Projection},
    select::Target,
};
use chipwise_ops_prismatic::floor::{FloorDirection, FloorFinish, FloorOptions, FloorPattern};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

use crate::{Operation, finish_selection::flat_target_faces};

use super::spec::params::{
    BOUNDARY_CLEANUP, CUT_DIRECTION, CUT_OVER_HOLES, FEED, FLOOR_ENTRY, FLOOR_SKIN, LEAVE_FLOORS,
    LEAVE_WALLS, LINKING, PASS_ANGLE, PATTERN, PLUNGE, Param, SPINDLE_RPM, STEPDOWN, STEPOVER,
};
use super::{
    NextPlanError, NextPlanInput, NextPlanner, OperationExecution, PlanChain, PlannedOperation,
    input_error, next_surface::selection_for_target,
};

pub(super) struct Planner;

impl NextPlanner for Planner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let error = |message: String| input_error(op, message);
        let calculated = op.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = input.tool.ok_or_else(|| {
            error(
                calculated["notes"][0]
                    .as_str()
                    .unwrap_or("Select a flat or bull-nose end mill for floor finishing.")
                    .into(),
            )
        })?;
        if !matches!(tool["type"].as_str(), Some("end_mill" | "bull_mill")) {
            return Err(error(
                "Floor finishing requires a flat or bull-nose end mill with a flat cutting bottom."
                    .into(),
            ));
        }
        let tool_id = tool["id"]
            .as_str()
            .ok_or_else(|| error("The floor finishing cutter has no catalog ID.".into()))?;
        if let Some(note) = calculated["notes"][0].as_str()
            && calculated["tool"].is_null()
        {
            return Err(error(note.into()));
        }
        let number = |param: &Param<f64>, default| {
            parameter(op, param).map_or(Ok(default), |value| {
                param
                    .decode(Some(value))
                    .ok_or_else(|| error(format!("{} must be a finite number.", param.key())))
            })
        };
        let positive = |param: &Param<f64>| {
            let value = number(param, 0.0)?;
            if value <= 0.0 {
                return Err(error(format!("{} must be positive.", param.key())));
            }
            Ok(value)
        };
        let allowance = |param: &Param<f64>| {
            let value = number(param, 0.0)?;
            if value < 0.0 {
                return Err(error(format!("{} must be nonnegative.", param.key())));
            }
            Ok(value)
        };
        let feed = positive(&FEED)?;
        let plunge = positive(&PLUNGE)?;
        let rpm = positive(&SPINDLE_RPM)?;
        let step = positive(&STEPOVER)?;
        if let Some(cap) = crate::cutting::flat_finish_max_stepover_mm(tool)
            && step > cap
        {
            return Err(error(format!(
                "The finishing stepover must be greater than zero and at most {cap} mm for the selected cutter."
            )));
        }
        let wall = allowance(&LEAVE_WALLS)?;
        let floor = allowance(&LEAVE_FLOORS)?;
        let direction = match CUT_DIRECTION.decode(parameter(op, &CUT_DIRECTION)) {
            None | Some("climb") => FloorDirection::Climb,
            Some("conventional") => FloorDirection::Conventional,
            _ => {
                return Err(error(
                    "Floor cutting direction must be climb or conventional.".into(),
                ));
            }
        };
        let pattern = match PATTERN.decode(parameter(op, &PATTERN)) {
            Some("offset") => FloorPattern::Offset { inside_out: true },
            Some("offset-outside-in") => FloorPattern::Offset { inside_out: false },
            name @ (None | Some("parallel" | "zigzag")) => {
                let zigzag = match LINKING.decode(parameter(op, &LINKING)) {
                    None => name == Some("zigzag"),
                    Some("zigzag") => true,
                    Some("one-way" | "oneWay") => false,
                    _ => return Err(error("Floor linking must be one-way or zigzag.".into())),
                };
                FloorPattern::Parallel {
                    angle_rad: parameter(op, &PASS_ANGLE)
                        .map(|_| number(&PASS_ANGLE, 0.0).map(f64::to_radians))
                        .transpose()?,
                    zigzag,
                }
            }
            _ => {
                return Err(error(
                    "Choose parallel, zigzag or offset floor finishing.".into(),
                ));
            }
        };
        let resolved = input.frame.clone().map_err(error)?;
        let chart = resolved.chart();
        let faces = flat_target_faces(input.geometry).map_err(error)?;
        let detect_z = if faces.is_empty() {
            Some(
                input.geometry["floor_z"]
                    .as_f64()
                    .filter(|z| z.is_finite())
                    .ok_or_else(|| {
                        error("Select horizontal floor faces or supply the floor Z.".into())
                    })?,
            )
        } else {
            None
        };
        let target = if detect_z.is_some() {
            Target::WholePart
        } else {
            Target::Faces(faces.iter().copied().collect())
        };
        let mut selection = selection_for_target(&input, target)?;
        if selection.slope.take().is_some_and(|(min, _)| min > 0.0) {
            return Err(error(
                "Floor finishing requires a slope range that includes horizontal faces.".into(),
            ));
        }
        let boundary_cleanup = parameter(op, &BOUNDARY_CLEANUP).map_or(Ok(false), |value| {
            BOUNDARY_CLEANUP
                .decode(Some(value))
                .ok_or_else(|| error("Choose whether to include a boundary cleanup pass.".into()))
        })?;
        let cut_over_holes_mm = number(&CUT_OVER_HOLES, crate::cutting::DEFAULT_CUT_OVER_HOLES_MM)?;
        if cut_over_holes_mm < 0.0 {
            return Err(error(format!(
                "{} must be nonnegative.",
                CUT_OVER_HOLES.key()
            )));
        }
        let pattern = FloorFinish::new(FloorOptions {
            stepover_mm: step,
            wall_allowance_mm: wall,
            floor_allowance_mm: floor,
            pattern,
            boundary_cleanup,
            direction,
            detect_z,
            cut_over_holes_mm,
        });
        let nominal_skin = crate::cutting::DEFAULT_FLOOR_SKIN_MM;
        let max_depth = number(&STEPDOWN, nominal_skin)?;
        let cap = crate::cutting::FLAT_FINISH_MAX_STEPDOWN_MM;
        if max_depth <= 0.0 || max_depth > cap {
            return Err(error(format!(
                "The finishing stepdown limit must be greater than zero and at most {cap:.2} mm."
            )));
        }
        let skin = FLOOR_SKIN
            .decode(FLOOR_SKIN.get(calculated))
            .unwrap_or(nominal_skin);
        let mut links = pattern.link_options(max_depth, skin.min(max_depth));
        // The pattern comes in from an open side where a row starts at one.
        // Elsewhere it drops straight down beside the wall's allowance and
        // plunges through the floor skin. Asked to ramp, it ramps along the
        // row through the skin instead. Asked for a helix, it comes down on
        // one, as wide as fits, and ramps where none does (#177).
        let helices = match parameter(op, &FLOOR_ENTRY).map(|value| FLOOR_ENTRY.decode(Some(value)))
        {
            None | Some(Some("auto")) => 0..0,
            Some(Some("ramp")) => {
                links.drop_beside_stock_rim = 0.0;
                0..0
            }
            Some(Some("helix")) => {
                links.drop_beside_stock_rim = 0.0;
                helix_entries(&mut links.entry)
            }
            Some(_) => {
                return Err(error(
                    "Choose automatic, ramp or helix for the floor entry.".into(),
                ));
            }
        };
        let lead_log = LeadLog::default();
        links.lead_log = Some(lead_log.clone());
        let one_way = links.full_retract_between_pieces;
        let job = OpInput {
            op: OpId(op.id.clone()),
            tool: ToolId(tool_id.into()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &resolved.policy(),
            projection: Projection::CheckOnlyAnalytic,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: detect_z.unwrap_or(0.0),
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: super::ramp_feed::entry_ramp_feed(
                    calculated,
                    Some(rpm),
                    plunge,
                    feed,
                    input.machine.max_feed_mm_min,
                    3.0,
                ),
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.safe_distance + links.retract_distance,
            parameters: Default::default(),
        };
        let selected = job.with_selection(&selection);
        let safe = super::finish_excess::safe_limits(
            links
                .finish_stock
                .expect("floor finishing checks its stock"),
            tool["diameter"].as_f64().unwrap_or(0.0),
            super::finish_excess::Engagement::Floor,
        );
        let (mut planned, warning) = super::finish_excess::plan(
            links,
            safe,
            input.resolved_setup,
            |links| chain(&selected.as_input(), links),
            |error| floor_link_error(error, input.resolved_setup, one_way),
        )?;
        planned.spindle_rpm = Some(rpm);
        if planned.path.is_some() {
            planned.execution = Some(OperationExecution {
                readouts: json!({"floorFinish": {"faces": faces}}),
                notes: helix_note(&helices, &lead_log.pieces())
                    .into_iter()
                    .collect(),
            });
        }
        super::finish_excess::warn(&mut planned, warning);
        Ok(planned)
    }
}

/// Helix radii tried in turn, as fractions of the cutter's diameter: the
/// widest that has room at the start of a row is taken.
const HELIX_RADII: [f64; 3] = [0.4, 0.25, 0.15];

/// Put helix entries after an entry from an open side and before the
/// pattern's own ramps, which stay as the way in where no helix fits.
/// Returns where in the list the helices are.
fn helix_entries(entries: &mut Vec<EntryStyle>) -> std::ops::Range<usize> {
    let ramp_angle = 3.0_f64.to_radians();
    let first = entries
        .iter()
        .take_while(|entry| matches!(entry, EntryStyle::FromOutsideStock { .. }))
        .count();
    entries.splice(
        first..first,
        HELIX_RADII.map(|radius_fraction| EntryStyle::Helix {
            radius_fraction,
            ramp_angle,
        }),
    );
    first..first + HELIX_RADII.len()
}

/// One plain line when rows that were to come down on a helix ramped in
/// instead. Rows entered from an open side, or through air, are as asked.
fn helix_note(helices: &std::ops::Range<usize>, pieces: &[PieceLinkReport]) -> Option<String> {
    if helices.is_empty() {
        return None;
    }
    let ramped = pieces
        .iter()
        .filter(|piece| {
            matches!(piece.entry, Some(EntrySelection::Style { index }) if index >= helices.end)
        })
        .count();
    (ramped > 0).then(|| {
        format!(
            "A helix entry did not fit on {ramped} {}: {} in instead. There is no room for the helix at the start of the row.",
            if ramped == 1 { "pass" } else { "passes" },
            if ramped == 1 { "it ramps" } else { "they ramp" },
        )
    })
}

#[cfg(test)]
mod entry_tests {
    use chipwise_camcore::link::{LeadSelection, LinkKind};

    use super::*;

    #[test]
    fn helices_go_after_the_open_side_and_before_the_patterns_ramps() {
        let ramp_angle = 3.0_f64.to_radians();
        let mut entries = vec![
            EntryStyle::FromOutsideStock { max_distance: 20.0 },
            EntryStyle::RampAlongPass { ramp_angle },
        ];
        let helices = helix_entries(&mut entries);
        assert_eq!(helices, 1..4);
        assert!(matches!(entries[0], EntryStyle::FromOutsideStock { .. }));
        let radii: Vec<f64> = entries[helices.clone()]
            .iter()
            .map(|entry| match entry {
                EntryStyle::Helix {
                    radius_fraction, ..
                } => *radius_fraction,
                other => panic!("{other:?}"),
            })
            .collect();
        // Widest first, so the helix shrinks before the style is given up.
        assert!(radii.windows(2).all(|pair| pair[0] > pair[1]), "{radii:?}");
        assert!(matches!(entries[4], EntryStyle::RampAlongPass { .. }));

        // Only a row that fell through to a ramp is worth a line.
        let piece = |entry| PieceLinkReport {
            piece_index: 0,
            pass_id: 0,
            reversed: false,
            incoming: LinkKind::Start,
            lead_in: LeadSelection::None,
            lead_out: LeadSelection::None,
            entry,
            lead_in_blocked: None,
            lead_out_blocked: None,
        };
        let taken = [
            piece(Some(EntrySelection::Style { index: 0 })),
            piece(Some(EntrySelection::Style { index: 2 })),
            piece(Some(EntrySelection::Air)),
            piece(None),
        ];
        assert_eq!(helix_note(&helices, &taken), None);
        let ramped = [
            piece(Some(EntrySelection::Style { index: 4 })),
            piece(Some(EntrySelection::Style { index: 1 })),
        ];
        assert_eq!(
            helix_note(&helices, &ramped).as_deref(),
            Some(
                "A helix entry did not fit on 1 pass: it ramps in instead. There is no room for the helix at the start of the row."
            )
        );
        assert_eq!(helix_note(&(0..0), &ramped), None);
    }
}

fn parameter<'a, T: ?Sized>(op: &'a Operation, param: &Param<T>) -> Option<&'a Value> {
    op.overrides
        .get(param.key())
        .or_else(|| param.get_resolved(&op.params))
        .or_else(|| param.get(op.calculated.as_ref()?))
        .filter(|value| !value.is_null())
}

fn floor_link_error(mut error: NextPlanError, setup: &Value, one_way: bool) -> NextPlanError {
    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
    {
        if source.kind == PlanErrorKind::ExcessFinishStock {
            *message = if let Some(point) = source.location
                && let Ok(transform) = crate::plan::setup_transform(setup)
            {
                let [x, y, z] = transform(point.to_array());
                let at = format!("at setup X{x:.2}, Y{y:.2}, Z{z:.2} mm");
                if source.message.starts_with("Incoming stock stands ") {
                    source.message.replacen(
                        "above the programmed tip.",
                        &format!("above the floor {at}."),
                        1,
                    )
                } else {
                    format!("{} Check {at}.", source.message)
                }
            } else {
                source.message.clone()
            };
            message.push_str(" Rough this area first by adding or enabling a roughing operation.");
            return error;
        }
        if source.kind != PlanErrorKind::NoAdmissibleEntry {
            return error;
        }
        let stock = source
            .message
            .split_once(" Incoming stock stands ")
            .map_or_else(String::new, |(_, height)| {
                format!(" Incoming stock stands {height}")
            });
        let advice = if one_way {
            "One-way finishing needs a cleared entry opening or room to ramp in the cutting direction before the row."
        } else {
            "Rough an entry opening or select a cutter with room to ramp within the floor."
        };
        *message = format!(
            "The cutter has no clear approach or withdrawal at this floor.{stock} {advice}"
        );
        if let Some(point) = source.location
            && let Ok(transform) = crate::plan::setup_transform(setup)
        {
            let [x, y, z] = transform(point.to_array());
            message.push_str(&format!(" Check near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm."));
        }
    }
    error
}

#[cfg(test)]
pub(super) mod tests;

//! Adapt an authored swarf operation to the standard job chain.

use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LeadStyle, LinkOptions},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
    select::Target,
};
use chipwise_geom::{Point3, Rigid, Unit3};
use chipwise_ops_multiaxis::swarf::{Swarf, SwarfDirection, SwarfInput, SwarfOptions};
use chipwise_toolpath::{OpId, ToolId};
use serde_json::{Value, json};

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
        let operation = input.operation;
        let error = |message| input_error(operation, message);
        let cut = operation.calculated.as_ref().unwrap_or(&Value::Null);
        let (cutter, tool) = input
            .tool
            .and_then(|tool| tool["id"].as_str().map(|id| (tool, id)))
            .ok_or_else(|| {
                error(
                    cut["notes"][0]
                        .as_str()
                        .unwrap_or("Select a swarf cutter from the effective tool catalog.")
                        .into(),
                )
            })?;
        let number = |key: &str| {
            operation
                .overrides
                .get(key)
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|number| number.is_finite())
                        .ok_or_else(|| error(format!("{key} must be a finite number")))
                })
                .transpose()
        };
        let positive_feed = |key: &str| {
            number(key)?
                .or_else(|| cut[key].as_f64())
                .filter(|&number| number.is_finite() && number > 0.0)
                .ok_or_else(|| error(format!("{key} must be positive")))
        };
        let feed = positive_feed("feed_mm_min")?;
        let plunge = positive_feed("plunge_mm_min")?;
        let allowance = number("radial_allowance_mm")?.unwrap_or(0.0);
        if allowance < 0.0 {
            return Err(error("Radial stock to leave must be nonnegative".into()));
        }
        let rows: [[f64; 3]; 3] = serde_json::from_value(input.resolved_setup["rotation"].clone())
            .map_err(|err| error(format!("Swarf setup rotation: {err}")))?;
        let origin: [f64; 3] = serde_json::from_value(input.resolved_setup["origin_model"].clone())
            .map_err(|err| error(format!("Swarf setup origin: {err}")))?;
        let [Some(x), Some(y), Some(z)] = rows.map(|row| Unit3::new(Point3::from_array(row)))
        else {
            return Err(error("Invalid swarf setup frame".into()));
        };
        let frame = Rigid::from_axes(Point3::from_array(origin), x, y, 1e-9)
            .map_err(|err| error(err.to_string()))?;
        let chart = PlaneChart::new(frame);
        let geometry = input.geometry;
        let (source, target) = if geometry["target_faces"].is_array() {
            (
                SwarfInput::Faces { toward_spindle: z },
                Target::Faces(
                    serde_json::from_value(geometry["target_faces"].clone())
                        .map_err(|err| error(format!("Swarf target faces: {err}")))?,
                ),
            )
        } else {
            let guide = |key: &str| {
                serde_json::from_value::<Vec<[f64; 3]>>(geometry[key].clone())
                    .map(|points| points.into_iter().map(Point3::from_array).collect())
                    .map_err(|err| {
                        error(format!("Swarf {key} must contain part-frame points: {err}"))
                    })
            };
            (
                SwarfInput::Guides {
                    lower: guide("lower_guide")?,
                    upper: guide("upper_guide")?,
                },
                Target::WholePart,
            )
        };
        let selection = selection_for_target(&input, target)?;
        let defaults = SwarfOptions::default();
        let direction = match operation
            .overrides
            .get("cut_direction")
            .filter(|value| !value.is_null())
            .unwrap_or(&cut["params"]["cut_direction"]["value"])
        {
            Value::Null => SwarfDirection::Climb,
            value if value == "climb" => SwarfDirection::Climb,
            value if value == "conventional" => SwarfDirection::Conventional,
            _ => {
                return Err(error(
                    "Swarf cutting direction must be climb or conventional".into(),
                ));
            }
        };
        let pattern = Swarf::new(
            source,
            SwarfOptions {
                axial_step_mm: number("stepdown_mm")?,
                floor_offset_mm: number("floor_offset_mm")?.unwrap_or(defaults.floor_offset_mm),
                max_segment_mm: number("max_segment_mm")?.unwrap_or(defaults.max_segment_mm),
                max_fanning_deg_per_mm: number("max_fanning_deg_per_mm")?
                    .unwrap_or(defaults.max_fanning_deg_per_mm),
                max_tilt_deg: number("max_tilt_deg")?.unwrap_or(defaults.max_tilt_deg),
                near_ruled_tolerance_mm: number("near_ruled_tolerance_mm")?
                    .unwrap_or(defaults.near_ruled_tolerance_mm),
                direction,
            },
        );
        let lateral_lead = LeadStyle::PerpendicularLine {
            length: cutter["diameter"].as_f64().unwrap_or(0.0).max(5.0),
        };
        let mut links = LinkOptions {
            lead_in: vec![lateral_lead, LeadStyle::None],
            lead_out: vec![lateral_lead, LeadStyle::None],
            ..LinkOptions::default()
        };
        // An exposed flank can enter from outside the blank and clear the
        // wall laterally before lifting.
        links
            .entry
            .sort_by_key(|style| !matches!(style, EntryStyle::FromOutsideStock { .. }));
        let job = OpInput {
            op: OpId(operation.id.clone()),
            tool: ToolId(tool.to_owned()),
            chart: &chart,
            region: None,
            pattern: &pattern,
            policy: &Fixed(z),
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance,
            depth: 0.0,
            feeds: MoveFeeds {
                cut: feed,
                lead: feed,
                plunge,
                ramp: plunge,
                link: feed,
                retract: feed,
                rapid: None,
            },
            clearance_margin: links.safe_distance + links.retract_distance,
            parameters: Default::default(),
        };
        let selected = job.with_selection(&selection);
        let mut planned = chain(&selected.as_input(), links)?;
        let report = pattern
            .report()
            .ok_or_else(|| error("The swarf planner returned no deviation report".into()))?;
        let (overcut, undercut) = report
            .passes
            .iter()
            .fold((0.0_f64, 0.0_f64), |worst, pass| {
                (
                    worst.0.max(pass.refined.max_overcut.mm),
                    worst.1.max(pass.refined.max_undercut.mm),
                )
            });
        planned.execution = Some(OperationExecution {
            readouts: json!({"swarfDeviation":report}),
            notes: vec![format!(
                "Predicted swarf deviation is {overcut:.4} mm overcut and {undercut:.4} mm undercut."
            )],
        });
        Ok(planned)
    }
}

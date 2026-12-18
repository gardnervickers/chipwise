use super::{Operation, Setting, Value, settings as fields, spec};
use crate::operation_settings::{NO_STOCK_ALLOWANCE_MM, roughing_engagement_for_width};
use crate::{JobPreferences, cutting::CutKind};
use serde_json::json;
use spec::{CalculatedParams, CutModel, CuttingSpec};

/// Cutting settings that have a starting value before there is a target.
/// The planner can refine these once it knows the feature and incoming stock.
pub fn starting_parameters(
    op: &Operation,
    preferences: &JobPreferences,
    tool: &Value,
    mut add: impl FnMut(&'static Setting, f64, &'static str),
) {
    // The registered cutting model owns the starting allowance. A wrapped
    // pocket, for example, uses roughing data despite having its own planner.
    let model = CuttingSpec::for_operation(op.kind).model;
    let mut exposed = |field: &'static Setting, value, source| {
        if op
            .kind
            .spec()
            .settings
            .iter()
            .any(|s| s.native == field.native)
        {
            add(field, value, source);
        }
    };
    match model {
        CutModel::Roughing
        | CutModel::Fixed(CutKind::Roughing)
        | CutModel::Smallest(CutKind::Roughing) => {
            let (walls, floors) = preferences.finish_allowance.values();
            exposed(&fields::LEAVE_WALLS, walls, "job");
            match crate::operation_settings::inherited_roughing_floor_stock(op.kind, floors) {
                Some(mm) => exposed(&fields::LEAVE_FLOORS, mm, "job"),
                None => exposed(&fields::LEAVE_FLOORS, NO_STOCK_ALLOWANCE_MM, "auto"),
            }
            if model == CutModel::Roughing
                && let Some(diameter) = tool["diameter"].as_f64()
            {
                let width = match op.overrides.get(fields::STEPOVER.native) {
                    Some(raw) => raw.as_f64(),
                    None => op
                        .recipe
                        .or_else(|| crate::cutting::CutRecipe::for_tool(tool).ok())
                        .map(|recipe| recipe.stepover),
                };
                if let Some(width) = width
                    && let Ok(automatic) = roughing_engagement_for_width(diameter, Some(width))
                {
                    let (percent, source) = preferences
                        .max_engagement_pct
                        .map_or((automatic, "auto"), |percent| (percent, "job"));
                    exposed(&fields::ENGAGEMENT, percent, source);
                }
            }
        }
        CutModel::FlatFinish
        | CutModel::Slot
        | CutModel::OutsideProfile
        | CutModel::Fixed(CutKind::Swarf) => {
            exposed(&fields::LEAVE_WALLS, NO_STOCK_ALLOWANCE_MM, "auto");
            exposed(&fields::LEAVE_FLOORS, NO_STOCK_ALLOWANCE_MM, "auto");
        }
        CutModel::Facing => exposed(
            &fields::LEAVE_FLOORS,
            crate::job::FacingHandoff::default().facing_allowance_mm,
            "auto",
        ),
        _ => {}
    }
}

/// Values derived from the planned geometry, entry moves and selected tool.
/// Use as defaults before applying native parameter tags and fixture limits.
/// An inspector can also show these suggestions before a path is available.
pub fn derived_parameters(
    op: &Operation,
    stock: &Value,
    geometry: &Value,
    tool: &Value,
    mut add: impl FnMut(&'static Setting, &Value, &str),
) {
    let calculated = op.calculated.as_ref().unwrap_or(&Value::Null);
    // Until the lead is set, its rows show the lead the toolpath takes: the
    // cutter-sized arc, or the straight line wear compensation turns on along.
    use crate::engine::leads::{DefaultLead, WEAR_LEAD_LINE_MM, default_lead};
    match default_lead(op, tool) {
        Some(DefaultLead::Arc(radius)) => add(&fields::LEAD_IN_RADIUS, &json!(radius), "calc"),
        Some(DefaultLead::WearLine) => {
            add(&fields::LEAD_IN_RADIUS, &json!(0.0), "calc");
            add(&fields::LEAD_IN_LINE, &json!(WEAR_LEAD_LINE_MM), "calc");
            add(&fields::LEAD_IN_PERPENDICULAR, &json!(true), "calc");
        }
        None => {}
    }
    // The Ramp row shows the feed the planned entry ramps run at. Before a
    // plan reports one, and for toolpaths that ramp at their plunge feed
    // until a ramp feed is set, it shows the plunge feed.
    if spec::native_spec(op.kind.as_str()).is_some_and(|strategy| {
        strategy
            .settings
            .iter()
            .any(|setting| setting.client == fields::RAMP.client)
    }) {
        let planned = &op.readouts[crate::engine::ramp_feed::RAMP_FEED_READOUT];
        if planned.is_number() {
            add(&fields::RAMP, planned, "calc");
        } else {
            add(&fields::RAMP, &calculated["plunge_mm_min"], "calc");
        }
    }
    if op.kind == spec::targets::ROUGHING {
        add(
            &fields::ADAPTIVE_TRAVERSAL,
            &json!(spec::adaptive::Traversal::default().as_str()),
            "auto",
        );
    }
    if calculated["stickout_mm"].is_null() {
        add(&fields::STICKOUT, &tool["stickout"], "auto");
    }
    match spec::native_spec(op.kind.as_str()).map_or(CalculatedParams::None, |strategy| {
        strategy.display.calculated_params
    }) {
        CalculatedParams::None => {}
        CalculatedParams::Facing => {
            let effective = &calculated["fixtureParams"]["floor_z_mm"];
            let floor = effective.get("value").unwrap_or(&geometry["floor_z"]);
            if let Some(total) = subtract(&stock["max"][2], floor) {
                add(
                    &fields::TOTAL_DEPTH,
                    &json!(total),
                    effective["source"].as_str().unwrap_or("calc"),
                );
            }
            if calculated["pattern"].is_null() {
                add(&fields::PATTERN, &json!("zigzag"), "auto");
            }
            if calculated["pass_angle_deg"].is_null() {
                add(&fields::PASS_ANGLE, &json!(0), "auto");
            }
        }
        CalculatedParams::Chamfer => {
            add(&fields::CHAMFER_WIDTH, &geometry["width"], "auto");
            if let Some(count) = crate::engine::chamfer::inward_passes(
                geometry,
                crate::engine::PlanOperation::unrecorded(op),
            ) {
                add(&fields::PASSES, &json!(count), "calc");
            }
        }
        CalculatedParams::Depth { top, bottom } => {
            if let Some(depth) = subtract(&geometry[top], &geometry[bottom]) {
                add(&fields::DEPTH, &json!(depth), "calc");
            }
        }
        CalculatedParams::Thread => {
            add(
                &fields::THREAD,
                geometry.get("designation").unwrap_or(&geometry["spec"]),
                "auto",
            );
            let dimensions = geometry["regions"]
                .as_array()
                .and_then(|groups| groups.first())
                .unwrap_or(geometry);
            add(&fields::THREAD_MAJOR, &dimensions["major"], "auto");
            add(&fields::PITCH, &dimensions["pitch"], "auto");
            add(&fields::DEPTH, &geometry["thread_depth_mm"], "auto");
        }
    }
}

fn subtract(high: &Value, low: &Value) -> Option<f64> {
    Some(high.as_f64()? - low.as_f64()?)
}

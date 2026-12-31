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
        | CutModel::Fixed(CutKind::Slot)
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

fn finish_leads(op: &Operation) -> &str {
    op.overrides
        .get(fields::FINISH_LEADS.native)
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            let shape = crate::engine::leads::shape_set(|key| {
                op.overrides.get(key).filter(|v| !v.is_null())
            });
            spec::params::finish_lead_default(op.kind, shape)
        })
}

/// A stored ramp or lead setting may be dormant. Keep its requested
/// value for later editing, but do not report it as effective.
pub fn inactive_finish_parameter(op: &Operation, field: &Setting) -> bool {
    use spec::FinishLinkCondition::*;
    match op.kind.spec().finish_link_condition(field) {
        Some(Ramps) => {
            op.overrides
                .get(fields::ALLOW_FINISH_RAMPS.native)
                .and_then(Value::as_bool)
                != Some(true)
        }
        Some(Custom) => finish_leads(op) != "custom",
        Some(SeparateExit) => {
            finish_leads(op) != "custom"
                || op
                    .overrides
                    .get(fields::LEAD_OUT_DIFFERENT.native)
                    .and_then(Value::as_bool)
                    != Some(true)
        }
        None => {
            matches!(field.visible_when, Some(spec::VisibleWhen::Truthy { key })
                if key == fields::LEAD_OUT_DIFFERENT.client)
                && op
                    .overrides
                    .get(fields::LEAD_OUT_DIFFERENT.native)
                    .and_then(Value::as_bool)
                    != Some(true)
        }
    }
}

/// Whether a pass setting is retained only for a later edit. Read the
/// same switches as calculation and planning.
pub fn inactive_pass_parameter(
    op: &Operation,
    field: &Setting,
    wall_preparation: bool,
    exterior_roughing: bool,
) -> bool {
    let overrides = &op.overrides;
    let depth_mode = matches!(
        op.kind,
        spec::OpKind::OutsideProfile | spec::OpKind::Trace | spec::OpKind::WrappedTrace
    ) && !wall_preparation;
    let single_depth = depth_mode
        && spec::params::multiple_depths(overrides.get(fields::MULTIPLE_DEPTHS.native))
            == Ok(false);
    match field.native {
        key if key == fields::STEPDOWN.native => single_depth,
        key if [
            fields::ROUGHING_STEPDOWN.native,
            fields::ROUGHING_STEPOVER.native,
            fields::ROUGHING_FEED.native,
        ]
        .contains(&key)
            && op.kind == spec::OpKind::OutsideProfile =>
        {
            !exterior_roughing
                || spec::params::roughing_passes(overrides) == Ok(false)
                || (key == fields::ROUGHING_STEPDOWN.native && single_depth)
        }
        key if [fields::FINISH_PASSES.native, fields::FINISH_STEPOVER.native].contains(&key)
            && op.kind == spec::OpKind::OutsideProfile =>
        {
            spec::params::finish_passes(overrides) == Ok(false)
        }
        key if [fields::FACE_SKIM.native, fields::FACE_SKIM_FEED.native].contains(&key)
            && op.kind == spec::OpKind::Facing =>
        {
            spec::params::face_skim(overrides) == Ok(false)
        }
        key if key == fields::TANGENT_END_EXTENSION.native
            && op.kind == spec::OpKind::OutsideProfile =>
        {
            overrides
                .get(fields::TANGENT_END_DIFFERENT.native)
                .and_then(Value::as_bool)
                != Some(true)
        }
        _ => false,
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
    let overrides = &op.overrides;
    if op.kind == spec::OpKind::OutsideProfile {
        if let Ok(roughing) = spec::params::roughing_passes(overrides) {
            add(&fields::ROUGHING_PASSES, &json!(roughing), "auto");
        }
        if let Ok(finishing) = spec::params::finish_passes(overrides) {
            add(&fields::FINISH_PASSES_ENABLED, &json!(finishing), "auto");
            if finishing {
                add(
                    &fields::FINISH_PASSES,
                    &json!(spec::params::FINISH_PASSES.default_number()),
                    "auto",
                );
            }
        }
    }
    if op.kind == spec::OpKind::Facing
        && let Ok(skim) = spec::params::face_skim(overrides)
    {
        add(&fields::FACE_SKIM_ENABLED, &json!(skim), "auto");
        if skim {
            add(
                &fields::FACE_SKIM,
                &json!(spec::params::FACE_SKIM.default_number()),
                "auto",
            );
        }
    }
    if op.kind.spec().uses_finish_links() {
        let stock = geometry
            .get(fields::STOCK_TO_LEAVE.native)
            .and_then(Value::as_f64)
            .unwrap_or(NO_STOCK_ALLOWANCE_MM);
        add(&fields::STOCK_TO_LEAVE, &json!(stock), "auto");
        add(&fields::ALLOW_FINISH_RAMPS, &json!(false), "auto");
        add(&fields::FINISH_LEADS, &json!(finish_leads(op)), "auto");
        if !inactive_finish_parameter(op, &fields::RAMP_ANGLE) {
            add(
                &fields::RAMP_ANGLE,
                &json!(spec::params::FINISH_ENTRY_RAMP_DEG),
                "auto",
            );
        }
    }
    // Until the lead is set, its rows show the lead the toolpath takes: the
    // cutter-sized arc, or the straight line wear compensation turns on along.
    use crate::engine::leads::{DefaultLead, WEAR_LEAD_LINE_MM, default_lead};
    match default_lead(op, tool).filter(|_| !inactive_finish_parameter(op, &fields::LEAD_IN_RADIUS))
    {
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
    if !inactive_finish_parameter(op, &fields::RAMP)
        && spec::native_spec(op.kind.as_str()).is_some_and(|strategy| {
            strategy
                .settings
                .iter()
                .any(|setting| setting.client == fields::RAMP.client)
        })
    {
        let planned = &op.readouts[crate::engine::ramp_feed::RAMP_FEED_READOUT];
        if planned.is_number() {
            add(&fields::RAMP, planned, "calc");
        } else {
            add(&fields::RAMP, &calculated["plunge_mm_min"], "calc");
        }
    }
    if op.kind == spec::targets::ROUGHING {
        let cutting = fields::FEED.native;
        if let Some(feed) = op
            .overrides
            .get(cutting)
            .or_else(|| op.params[cutting].get("value"))
            .or_else(|| calculated.get(cutting))
            .and_then(Value::as_f64)
            .or_else(|| op.recipe.map(|recipe| recipe.feed))
        {
            add(
                &fields::NO_ENGAGEMENT_FEED,
                &json!(spec::adaptive::default_no_engagement_feed(feed, feed, feed)),
                "calc",
            );
        }
        if let Some(diameter) = tool["diameter"].as_f64()
            && let Ok(heights) = spec::heights::Heights::from_overrides(&op.overrides)
            && let Some(distance) = spec::adaptive::default_stay_down_distance(
                diameter,
                heights.and_then(|h| h.retraction),
            )
        {
            add(&fields::STAY_DOWN, &json!(distance), "auto");
        }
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

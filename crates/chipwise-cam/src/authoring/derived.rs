use super::{Operation, Setting, Value, settings as fields, spec};
use serde_json::json;
use spec::CalculatedParams;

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
    // Until a lead-in radius is set, its row shows the cutter-sized arc the
    // toolpath leads in on.
    if let Some(radius) = crate::engine::leads::default_lead_radius(op, tool) {
        add(&fields::LEAD_IN_RADIUS, &json!(radius), "calc");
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
                add(&fields::PATTERN, &json!("parallel"), "auto");
            }
            if calculated["pass_angle_deg"].is_null() {
                add(&fields::PASS_ANGLE, &json!(0), "auto");
            }
            if calculated["linking"].is_null() {
                add(&fields::LINKING, &json!("zigzag"), "auto");
            }
        }
        CalculatedParams::Chamfer => add(&fields::CHAMFER_WIDTH, &geometry["width"], "auto"),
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
